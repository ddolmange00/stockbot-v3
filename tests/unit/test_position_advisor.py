"""월가 포지션 데스크 조언 엔진 — 사실 시트 수학 · 출력 검증 · 독트린 표기 · 캐시 · 라우트.

대표님 2026-08-02 질책 2건의 회귀 가드다.  ①"포지션 관리 조언이 너무 형편없다… 평단이 목표가보다
위에 있어도 보유하라고" ②*"어줍잖은 우리만의 필터에 걸려서 폭넓고 핵심적인 조언이 막히면 어캐"* —
그래서 이 파일은 **조언이 한 항목도 드롭되지 않는지**(구 ``house_rule_filtered`` 폐기 →
``doctrine_notes`` 표기)와 **물타기 판단(``averaging_down``)이 매번 강제되는지**를 함께 고정한다.
실사례(평단 34,000 · 현재가 21,300 · 목표 22,050 · 19주)를 fixture 로 쓴다.  실제 모델은 부르지
않는다(생성 함수 주입) — 이 파일은 네트워크 0 이다.
"""
from __future__ import annotations

import hashlib
import json
from decimal import Decimal
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis import position_advisor
from stockbot.analysis.position_advisor import (
    PROMPT_REVISION,
    SYSTEM_PROMPT,
    PositionAdviceUnavailable,
    advice_fingerprint,
    build_position_fact_sheet,
    consensus_facts,
    generate_position_advice,
    resolve_model,
    validate_advice,
)
from stockbot.analysis.review_external_position import review_manual_position
from stockbot.portfolio.manual_positions import ManualPosition
from stockbot.shared.paths import position_advice_path, scenario_queue_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app

_UPDATED_AT = "2026-08-01T09:20:30+09:00"
_SCENARIOS = (
    {
        "scenario_id": "sc-1", "playbook": "SWING_TREND_FOLLOW", "state": "APPROACH",
        "entry1": 20250.0, "entry2": None, "stop": 20000.0, "target": 22050.0,
        "trading_date": "2026-07-28",
    },
)


def _position(**changes) -> ManualPosition:
    values = {
        "symbol": "319400", "market": "KR",
        "avg_entry": Decimal("34000"), "quantity": Decimal("19"),
        "stop": None, "target": None, "note": None, "updated_at": _UPDATED_AT,
        "capital_base": Decimal("1000000"), "available_cash": Decimal("300000"),
    }
    values.update(changes)
    return ManualPosition(**values)


def _analysis() -> dict:
    return {
        "analysis_id": "analysis_a335db65",
        "revision": "company_analysis:stock_analyze_once.v1",
        "identity": {"name": "현대무벡스", "sector": "기계·장비", "market_cap_krw": 2_372_300_000_000},
        "market_snapshot": {"price": 21300.0},
        "technicals": {
            "price": 21300.0, "atr14": 2811.24, "rsi14": 45.63,
            "sma20": 21191.0, "sma60": 30062.83, "supply_zone_lo": 29094.97,
            "supply_bucket": "LIGHT",
        },
        "valuation": {"eps": 102.5, "per": 207.8, "pbr": None, "bps": None},
        "financial_periods": [
            {"period": "2025FY", "revenue": 393_940_640_251.0, "operating_profit": 18_212_543_309.0,
             "net_income": 11_293_835_158.0, "revenue_yoy_pct": 15.4,
             "operating_profit_yoy_pct": -25.88},
        ],
        "news": [{"title": "190억 국책과제 품은 현대무벡스", "published_at": "2026-07-31T12:14:00+09:00"}],
        "investor_flow": {"rows": [
            {"date": "2026-07-30", "foreign_net_qty": 1000.0, "institution_net_qty": 2000.0,
             "individual_net_qty": -3000.0},
            {"date": "2026-07-31", "foreign_net_qty": 500.0, "institution_net_qty": None,
             "individual_net_qty": -500.0},
        ]},
        "short_flow": {
            "sale_rows": [{"date": "2026-07-31", "short_volume_ratio_pct": 5.6,
                           "accum_short_ratio_pct": 2.23}],
            "loan_rows": [{"date": "2026-07-31", "balance_qty": 5_057_303.0,
                           "balance_change_qty": 53_804.0}],
        },
        "consensus": {
            "window_end": "2026-08-02",
            "firm_count": 6, "target_price_sample": 2, "target_price_avg": 10000.0,
            "opinions": [
                {"date": "2026-04-20", "firm": "한국투자", "opinion": "NotRated", "change": "NEW"},
                {"date": "2025-11-05", "firm": "NH투자", "opinion": "BUY", "change": "NEW",
                 "target_price": 13000.0},
                {"date": "2025-09-02", "firm": "신한투자증권", "opinion": "매수", "change": "NEW",
                 "target_price": 7000.0},
            ],
        },
        "derived_metrics": {"drawdown": {
            "peak_high": 50400.0, "peak_high_date": "2026-01-23",
            "drawdown_from_close_pct": 54.05, "drawdown_from_high_pct": 57.74,
        }},
        "missing_capabilities": ["short", "consensus"],
    }


def _review(position: ManualPosition | None = None, price: str | None = "21300"):
    return review_manual_position(
        position or _position(),
        current_price=None if price is None else Decimal(price),
        price_as_of="2026-08-01T22:16:54+00:00",
        price_source="company_analysis.quick.market_snapshot",
        scenarios=_SCENARIOS,
    )


def _sheet(**changes):
    position = changes.pop("position", _position())
    return build_position_fact_sheet(
        position, changes.pop("review", None) or _review(position),
        analysis=changes.pop("analysis", _analysis()), scenarios=_SCENARIOS,
    )


def _valid_output() -> dict:
    return {
        "verdict": "REDUCE",
        "primary_action": "TRIM",
        "action_case_id": "SELL_TRIM50",
        "thesis_direction": "BEARISH",
        "action_rationale": [
            "목표가가 평단 아래이고 60일선도 회복하지 못했다.",
            "축소 뒤 현금을 확보해 단일 종목 노출을 낮추는 편이 유리하다.",
        ],
        "conviction": 4,
        "headline": "[319400] 목표 22,050 에 도달해도 평단 대비 -35.15% 로 손실이 확정되는 구조다.",
        "position_math": [
            "목표 22,050 도달 시 평단 대비 -35.15%",
            "손절 20,000 도달 시 -41.18%",
            "본전까지 필요한 상승률 59.62%",
        ],
        "averaging_down": {
            "stance": "NO",
            "reasoning": "60일선 30,062 아래 하락 추세이고 목표가조차 평단 밑이라 평단을 낮춰도"
                         " 회복 경로가 열리지 않는다.",
            "plan": None,
        },
        "stop_adjustment": "20,300 위로 타이트하게 올려 손실을 -41% 이내로 묶어라.",
        "strategy": [
            "20,000 이탈 시 전량 정리",
            "22,050 도달 시 절반 축소",
            "23,000 회복 확인 시 잔량 재평가",
        ],
        "risks": ["반등이 20일선에서 막힐 수 있다", "수급이 개인 위주다"],
        "invalidation": "20,000 종가 이탈 시 반등 시나리오 폐기",
        "checkpoints": ["다음 분기 실적", "외국인 순매수 전환 여부"],
    }


# --- 사실 시트 수학 -----------------------------------------------------------
class TestFactSheetMath:
    def test_recovery_math_and_scale_in_simulation_are_computed_by_us(self):
        """LLM 은 산수를 하지 않는다 — 회복 수학·물타기 시뮬을 우리가 계산해 문자열로 싣는다."""
        facts = _sheet().facts

        assert facts["내_포지션"]["평가손익률"] == "-37.35%"
        assert facts["회복_수학"]["본전까지_필요_상승률"] == "59.62%"
        assert facts["회복_수학"]["목표_도달시_손익률"] == "-35.15%"
        assert facts["회복_수학"]["손절_도달시_손익률"] == "-41.18%"
        cases = facts["추가매수_시뮬레이션"]["케이스"]
        # 19주의 25% = 4.75주 → 정수 4주((646,000+85,200)/23 = 31,791.30)
        assert cases[0]["추가_주수"] == "4" and cases[0]["새_평단"] == "31,791.30"
        assert cases[0]["새_평단까지_필요_상승률"] == "49.25%"
        # 19주의 50% = 9.5주 → 9주((646,000+191,700)/28 = 29,917.86)
        assert cases[1]["추가_주수"] == "9" and cases[1]["새_평단"] == "29,917.86"
        assert cases[1]["새_평단까지_필요_상승률"] == "40.46%"
        # 이 표는 회복 민감도다. 실제 수량 권위는 총 시드·가용 현금으로 계산한 액션 후보에만 있다.
        usage = facts["추가매수_시뮬레이션"]["사용법"]
        assert "회복 민감도" in usage and "자본제약_액션후보" in usage

    def test_scale_in_is_skipped_with_a_reason_when_it_cannot_be_computed(self):
        one_share = _sheet(position=_position(quantity=Decimal("1")))
        no_price = _sheet(review=_review(price=None))

        assert one_share.facts["추가매수_시뮬레이션"]["케이스"] == []
        assert "1주 미만" in one_share.facts["추가매수_시뮬레이션"]["산출_불가"][0]
        assert no_price.facts["추가매수_시뮬레이션"]["케이스"] == []
        assert "현재가" in no_price.facts["추가매수_시뮬레이션"]["산출_불가"][0]

    def test_consensus_facts_recompute_honestly_from_stored_opinions(self):
        """저장본 요약(10,000 · 6개사)을 그대로 싣지 않고 원 행에서 다시 계산한다."""
        facts = consensus_facts(_analysis()["consensus"])

        assert facts["평균_목표주가"] is None       # 낡은 2건의 평균을 컨센서스로 내보내지 않는다
        assert facts["목표가_제시_증권사_수"] == "2개사"
        assert facts["의견_증권사_수"] == "3개사"
        assert "최근 180일 내 목표가 제시 0건" in facts["최신성"]
        assert facts["최근_의견"][0]["목표주가"] == "미제시"

    def test_bot_verdict_and_counter_evidence_reach_the_prompt(self):
        facts = _sheet().facts

        assert facts["봇_판정"]["판정"] == "HOLD"
        assert "TARGET_BELOW_BREAKEVEN" in facts["봇_판정"]["반대증거"]
        assert facts["봇_시나리오_큐"][0]["플레이북"] == "SWING_TREND_FOLLOW"
        assert facts["데이터_결손"] == ["short", "consensus"]

    def test_missing_analysis_is_stated_not_invented(self):
        facts = build_position_fact_sheet(_position(), _review(), analysis=None).facts

        assert facts["기술_지표"] == {} and facts["애널리스트_컨센서스"] is None
        assert facts["데이터_결손"] == ["종목 분석 없음 — [분석] 미실행"]

    def test_capital_cases_are_cash_bounded_and_math_is_owned_by_the_system(self):
        sheet = _sheet()
        facts = sheet.facts
        cases = {case.case_id: case for case in sheet.action_cases}

        assert facts["자본_컨텍스트"] == {
            "통화": "KRW",
            "총_운용시드": "1,000,000",
            "추가투자가능_현금": "300,000",
            "현재_포지션비중": "40.47%",
            "가용현금비중": "30.00%",
            "입력_정합_경고": None,
            "정합_영수증": {
                "consistent": True,
                "capital_base": "1000000",
                "available_cash": "300000",
                "position_value": "404700",
                "minimum_capital": "704700",
                "currency": "KRW",
            },
        }
        assert cases["BUY_L1_CASH50"].notional == Decimal("149100")
        assert cases["BUY_L1_CASH50"].cash_after == Decimal("150900")
        assert cases["BUY_L1_CASH50"].resulting_avg_entry == Decimal("30580.77")
        assert cases["BUY_L1_CASH100"].notional <= Decimal("300000")
        assert cases["BUY_L1_CASH100"].cash_after >= 0
        assert cases["SELL_TRIM50"].quantity_delta == Decimal("-9")
        assert all(case.cash_after >= 0 for case in sheet.action_cases)

    def test_inconsistent_capital_context_keeps_exit_cases_but_creates_no_add_capacity(self):
        position = _position(capital_base=Decimal("500000"), available_cash=Decimal("150000"))
        sheet = build_position_fact_sheet(
            position, _review(position), analysis=_analysis(), scenarios=_SCENARIOS,
        )

        assert all(not case.case_id.startswith("BUY_") for case in sheet.action_cases)
        assert any(case.case_id == "SELL_ALL" for case in sheet.action_cases)
        assert "추가매수 후보를 만들지 않았다" in sheet.facts["자본_컨텍스트"]["입력_정합_경고"]

    def test_winning_position_gets_pyramid_candidates_instead_of_averaging_labels(self):
        position = _position(avg_entry=Decimal("18000"))
        sheet = build_position_fact_sheet(
            position, _review(position), analysis=_analysis(), scenarios=_SCENARIOS,
        )

        current_case = next(case for case in sheet.action_cases if case.case_id == "BUY_L1_CASH25")
        assert current_case.compatible_actions == ("PYRAMID",)
        assert "TAKE_PROFIT" in next(
            case for case in sheet.action_cases if case.case_id == "SELL_TRIM50"
        ).compatible_actions
        assert "STOP_LOSS" not in next(
            case for case in sheet.action_cases if case.case_id == "SELL_ALL"
        ).compatible_actions

    def test_losing_position_cannot_call_a_loss_realization_take_profit(self):
        cases = {case.case_id: case for case in _sheet().action_cases}

        assert "TAKE_PROFIT" not in cases["SELL_TRIM50"].compatible_actions
        assert "TAKE_PROFIT" not in cases["SELL_ALL"].compatible_actions

    def test_market_context_and_full_research_axes_reach_the_fact_sheet(self):
        analysis = {
            **_analysis(),
            "business_facts": [{"text": "물류 자동화 사업"}],
            "governance": {"events": [{"kind": "capital_raise"}]},
            "investment_sleeves": [{"sleeve": "BUFFETT_CORE", "score": 72}],
        }
        context = {"effective_key_levels": {"support": 20500, "resistance": 23000}}

        sheet = build_position_fact_sheet(
            _position(), _review(), analysis=analysis, scenarios=_SCENARIOS, context=context,
        )
        facts = sheet.facts

        assert facts["사업_사실"][0]["text"] == "물류 자동화 사업"
        assert facts["지배구조_자본이벤트"]["events"][0]["kind"] == "capital_raise"
        assert facts["투자_관점_sleeves"][0]["score"] == 72
        assert facts["시장_횡단면_차트맥락"]["effective_key_levels"]["support"] == 20500
        support_case = next(
            case for case in sheet.action_cases if case.trigger_price == Decimal("20500")
        )
        assert support_case.trigger_basis == "지지선"


# --- 출력 검증 · 독트린 표기(드롭 금지) ----------------------------------------
class TestOutputValidation:
    def test_valid_output_passes_with_authority_and_no_flags(self):
        advice = validate_advice(_valid_output(), _sheet())

        assert advice["verdict"] == "REDUCE" and advice["conviction"] == 4
        assert advice["execution_authority"] == "ADVISORY_ONLY"
        assert advice["doctrine_notes"] == [] and advice["math_mismatch"] == []
        assert advice["schema_shortfall"] == []
        assert advice["house_rule_filtered"] == []  # 폐기된 드롭 필터 자리(하위호환 빈 배열)
        assert advice["averaging_down"]["stance"] == "NO"
        assert advice["stop_adjustment"].startswith("20,300 위로 타이트하게")
        assert advice["primary_action"] == "TRIM"
        assert advice["selected_action_case"]["case_id"] == "SELL_TRIM50"

    def test_known_other_sector_cannot_replace_the_position_subject(self):
        sheet = build_position_fact_sheet(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            context={"subject_contract": {"forbidden_sector_labels": ["전기·전자"]}},
        )
        raw = _valid_output()
        raw["action_rationale"] = [
            "전기·전자 섹터 특성상 반등을 기대한다.", raw["action_rationale"][1],
        ]

        assert validate_advice(raw, sheet) is None

    @pytest.mark.parametrize("primary,case_id", [
        ("TRIM", "DOES_NOT_EXIST"),
        ("PYRAMID", "SELL_TRIM50"),
        ("HOLD", "SELL_TRIM50"),
    ])
    def test_model_cannot_invent_or_mismatch_a_capital_action_case(self, primary, case_id):
        raw = {**_valid_output(), "primary_action": primary, "action_case_id": case_id}

        assert validate_advice(raw, _sheet()) is None

    @pytest.mark.parametrize("primary,legacy_verdict,case_id,derived", [
        ("EXIT", "HOLD", "SELL_ALL", "EXIT"),
        ("HOLD", "EXIT", None, "HOLD"),
        ("TRIM", "EXIT", "SELL_TRIM50", "REDUCE"),
    ])
    def test_legacy_verdict_is_ignored_and_derived_from_primary_action(
        self, primary, legacy_verdict, case_id, derived,
    ):
        raw = {
            **_valid_output(), "primary_action": primary, "verdict": legacy_verdict,
            "action_case_id": case_id,
        }

        advice = validate_advice(raw, _sheet())

        assert advice is not None and advice["verdict"] == derived

    def test_hold_requires_no_transaction_case(self):
        raw = {
            **_valid_output(), "verdict": "HOLD", "primary_action": "HOLD",
            "action_case_id": None, "thesis_direction": "NEUTRAL",
        }

        advice = validate_advice(raw, _sheet())

        assert advice["primary_action"] == "HOLD"
        assert advice["selected_action_case"] is None

    def test_unknown_filing_citation_is_rejected(self):
        raw = _valid_output()
        raw["action_rationale"] = [
            "공시 본문상 신규 계약이 확인됐다 [F-NOT-REAL].",
            "가격은 60일선 아래다.",
        ]

        assert validate_advice(raw, _sheet()) is None

    def test_current_filing_hard_block_cannot_be_overridden_by_add_exposure(self):
        analysis = {
            **_analysis(),
            "pit_cutoff": "2026-08-12T00:00:00+00:00",
            "disclosures": [{
                "receipt_no": "202608120001",
                "filed_at": "2026-08-11T00:00:00+00:00",
                "form_type": "8-K",
                "document_status": "STRUCTURED",
                "deterministic_block_reasons": ["BANKRUPTCY"],
                "filing_items": ["1.03"],
            }],
        }
        sheet = build_position_fact_sheet(
            _position(), _review(), analysis=analysis, scenarios=_SCENARIOS,
        )
        raw = {
            **_valid_output(),
            "verdict": "HOLD",
            "primary_action": "AVERAGE_DOWN",
            "action_case_id": "BUY_L1_CASH25",
            "averaging_down": {
                "stance": "YES_NOW", "reasoning": "현재가에서 지지가 확인됐다.",
                "plan": "21,300원에서 3주를 더 사고 새 평단은 시스템 후보를 따른다.",
            },
        }

        assert sheet.facts["공시_인텔리전스"]["deterministic_gate"]["hard_block"] is True
        assert validate_advice(raw, sheet) is None

    @pytest.mark.parametrize("mutation", [
        {"conviction": 9},                        # 1~5 밖
        {"conviction": "높음"},
        {"headline": ""},
        {"strategy": []},
        {"position_math": []},
    ])
    def test_schema_violations_are_rejected_whole(self, mutation):
        assert validate_advice({**_valid_output(), **mutation}, _sheet()) is None

    @pytest.mark.parametrize("stance", ["YES_NOW", "yes_at_level", "NO", "CONDITIONAL"])
    def test_every_stance_in_the_enum_is_accepted_and_normalized(self, stance):
        raw = _valid_output()
        raw["averaging_down"] = {
            "stance": stance,
            "reasoning": "20일선 21,191 을 지지로 되돌림 중이라 첫 반등 구간은 유효하다.",
            "plan": "21,300 에서 기존 수량의 25%(4주) 추가 — 새 평단 31,791.30, 본전까지 49.25%.",
        }

        advice = validate_advice(raw, _sheet())

        assert advice["averaging_down"]["stance"] == stance.upper()
        assert advice["doctrine_notes"] == []

    @pytest.mark.parametrize("averaging", [
        None,                                                        # 필드 자체 누락
        "물타기 금지",                                                # Mapping 아님
        {"stance": "MAYBE", "reasoning": "애매하다"},                  # enum 밖
        {"stance": "NO", "reasoning": ""},                           # 근거 없음
        {"stance": "YES_NOW", "reasoning": "싸다", "plan": None},      # YES 인데 계획 없음
        {"stance": "YES_AT_LEVEL", "reasoning": "지지 확인 후",
         "plan": "지지선에서 조금 더 산다"},                            # 계획에 가격 없음
    ])
    def test_averaging_down_judgement_is_required_and_retried(self, averaging):
        """물 탈 자리인지에 대한 명시 판단이 없으면 strict 에서 되돌린다(= 재시도 트리거)."""
        raw = {**_valid_output(), "averaging_down": averaging}

        assert validate_advice(raw, _sheet()) is None

    def test_missing_averaging_down_is_disclosed_when_the_retry_also_fails(self):
        """재시도까지 실패하면 판단 없음을 **숨기지 않고** 미달로 적은 채 조언은 살린다."""
        raw = {**_valid_output(), "averaging_down": None}

        lenient = validate_advice(raw, _sheet(), strict=False)

        assert lenient["averaging_down"] is None
        assert lenient["schema_shortfall"] == [
            "averaging_down 판단 없음(물 탈 자리인지 명시하지 않았다)"
        ]
        assert lenient["strategy"] == _valid_output()["strategy"]  # 조언 본문은 그대로 산다

    def test_an_unusable_stance_still_keeps_the_reasoning_text(self):
        """stance 는 못 써도 근거 문장은 살린다 — 필터가 조언을 삼키지 않는다(내용 삭제 0)."""
        raw = {**_valid_output(), "averaging_down": {
            "stance": "관망", "reasoning": "60일선 회복 전까지는 손댈 자리가 아니다.", "plan": None,
        }}

        lenient = validate_advice(raw, _sheet(), strict=False)

        assert lenient["averaging_down"] == {
            "stance": None, "reasoning": "60일선 회복 전까지는 손댈 자리가 아니다.", "plan": None,
        }
        assert lenient["schema_shortfall"] == ["averaging_down.stance 가 enum 밖이다: '관망'"]

    def test_planless_yes_stance_survives_the_retry_with_a_note(self):
        raw = {**_valid_output(), "averaging_down": {
            "stance": "YES_NOW", "reasoning": "싸 보인다", "plan": None,
        }}

        lenient = validate_advice(raw, _sheet(), strict=False)

        assert lenient["averaging_down"]["stance"] == "YES_NOW"
        assert lenient["doctrine_notes"] == [
            "⚠ 물타기 판단(YES_NOW): 가격·수량 계획이 비었다 — 계획 없는 물타기는 충동 물타기다"
        ]

    def test_plan_without_a_quantity_is_annotated_not_dropped(self):
        raw = {**_valid_output(), "averaging_down": {
            "stance": "YES_AT_LEVEL", "reasoning": "20,000 지지 확인 시",
            "plan": "20,000 까지 기다렸다 산다",
        }}

        advice = validate_advice(raw, _sheet())

        assert advice["averaging_down"]["plan"] == "20,000 까지 기다렸다 산다"
        assert advice["doctrine_notes"] == [
            "⚠ 물타기 계획에 수량(비율·주수)이 없다 — 가격만으로는 계획이 완성되지 않는다"
        ]

    def test_no_strategy_item_is_ever_dropped_only_annotated(self):
        """대표님 2026-08-02 지시의 핵심 회귀 가드 — 필터가 조언을 삼키지 않는다."""
        raw = _valid_output()
        raw["strategy"] = [
            "지금 추가 매수해 평단을 낮춘다",                   # 계획 없는 물타기 = 표기만
            "20,000 이탈 시 전량 정리",
            "20,250 재진입 조건 충족 시 계획된 2차 매수 집행",   # 가격+조건 = 표기 없음
        ]

        advice = validate_advice(raw, _sheet())

        assert advice["strategy"] == raw["strategy"]              # 한 항목도 사라지지 않는다
        assert advice["house_rule_filtered"] == []
        assert advice["doctrine_notes"] == [
            "⚠ 대응 전략 1번: 가격·조건 없는 추가매수 언급 — 충동 물타기와 계획 물타기를 가르는 것은"
            " 계획의 유무다"
        ]

    def test_stop_lowering_survives_with_a_note_and_prohibitions_stay_silent(self):
        raw = _valid_output()
        raw["strategy"] = [
            "손절선을 18,000 으로 낮춰 여유를 준다",   # 불변식과 긴장 = 표기 + 그대로 노출
            "손절을 낮추지 말고 20,000 을 유지한다",   # 금지 문장 = 표기 없음
            "추가 매수는 하지 않는다",                 # 금지 문장 = 표기 없음
        ]

        advice = validate_advice(raw, _sheet())

        assert advice["strategy"] == raw["strategy"]
        assert advice["doctrine_notes"] == [
            "⚠ 대응 전략 1번: 손절을 낮추라는 제안 — 봇 불변식(손절은 올릴 수만 있다)과"
            " 어긋난다(수동 판단 몫)"
        ]

    def test_a_tight_stop_recommendation_passes_untouched(self):
        """대표님이 원한 조언("손절 타이트하게 잡아라") 자체는 표기 대상이 아니다."""
        raw = {**_valid_output(),
               "stop_adjustment": "20,300 위로 타이트하게 올려 손실을 -41% 이내로 묶어라."}

        advice = validate_advice(raw, _sheet())

        assert advice["stop_adjustment"] == raw["stop_adjustment"]
        assert advice["doctrine_notes"] == []

    @pytest.mark.parametrize("raw_text,expected", [
        ("손절가를 올릴 필요 없음(null)", "손절가를 올릴 필요 없음"),
        ("손절을 옮길 필요 없다(null).", "손절을 옮길 필요 없다."),
        ("(null)", None),
        ("null", None),
    ])
    def test_literal_null_artifacts_are_normalized_not_shown(self, raw_text, expected):
        """모델이 JSON null 대신 문장에 적어 넣는 "(null)" 은 조언이 아니라 스키마 부스러기다."""
        advice = validate_advice({**_valid_output(), "stop_adjustment": raw_text}, _sheet())

        assert advice["stop_adjustment"] == expected

    def test_stop_adjustment_that_loosens_is_annotated(self):
        raw = {**_valid_output(), "stop_adjustment": "손절을 18,000 으로 낮춰 여유를 줘라."}

        advice = validate_advice(raw, _sheet())

        assert advice["stop_adjustment"] == "손절을 18,000 으로 낮춰 여유를 줘라."
        assert advice["doctrine_notes"] == [
            "⚠ 손절 조정 제안: 손절을 낮추라는 제안 — 봇 불변식(손절은 올릴 수만 있다)과"
            " 어긋난다(수동 판단 몫)"
        ]

    @pytest.mark.parametrize("text", [
        "손절을 낮춘다", "손절선을 넓힌다", "손절을 내린다", "손절 폭을 늘린다",
        "스탑을 조금 완화한다", "손절가를 하향 조정한다",
    ])
    def test_common_stop_loosening_conjugations_are_detected(self, text):
        """어간만 보던 구 정규식이 "낮춘다"·"넓힌다" 같은 최빈 종결형을 놓쳤다(실측 확인 후 수리)."""
        advice = validate_advice({**_valid_output(), "stop_adjustment": text}, _sheet())

        assert advice["stop_adjustment"] == text          # 여전히 지우지 않는다
        assert len(advice["doctrine_notes"]) == 1 and "손절" in advice["doctrine_notes"][0]

    def test_raising_the_stop_is_never_annotated(self):
        for text in ["손절을 20,300 으로 올린다", "손절선을 상향 조정해 타이트하게 가져가라"]:
            advice = validate_advice({**_valid_output(), "stop_adjustment": text}, _sheet())
            assert advice["doctrine_notes"] == []

    def test_output_made_only_of_add_and_loosen_items_is_still_delivered(self):
        """구 계약은 이런 답을 통째로 버렸다 — 지금은 전부 보여주고 표기만 붙인다."""
        raw = _valid_output()
        raw["strategy"] = ["물타기로 평단을 낮춘다", "손절을 넓힌다", "비중 확대"]

        advice = validate_advice(raw, _sheet())

        assert advice["strategy"] == raw["strategy"]
        assert len(advice["doctrine_notes"]) == 3

    def test_percentages_that_contradict_our_math_are_flagged_not_hidden(self):
        raw = _valid_output()
        raw["position_math"] = [
            "목표 도달 시 평단 대비 -12.00%",   # 우리 값 -35.15% 와 불일치
            "손절 도달 시 -41.18%",             # 일치
            "본전까지 59.4%",                   # 59.62% 와 ±0.5%p 안 = 허용
        ]

        advice = validate_advice(raw, _sheet())

        assert advice["math_mismatch"] == ["-12.00%"]
        assert len(advice["position_math"]) == 3  # 드롭하지 않는다 — 드러낸다

    def test_thin_output_is_retried_then_accepted_with_the_shortfall_recorded(self):
        thin = _valid_output()
        thin["strategy"] = ["20,000 이탈 시 전량 정리"]

        assert validate_advice(thin, _sheet()) is None                 # 1차: 하한 미달 → 재시도
        lenient = validate_advice(thin, _sheet(), strict=False)
        assert lenient["strategy"] == ["20,000 이탈 시 전량 정리"]
        assert lenient["schema_shortfall"] == ["strategy 3개 이상 요구 — 1개"]


# --- 생성·재시도·캐시 ---------------------------------------------------------
class TestGenerationAndCache:
    def test_english_headline_reuses_same_output_korean_position_rationale(self, tmp_path):
        raw = {**_valid_output(), "headline": "[319400] Reduce exposure at the next rebound."}

        advice, cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=lambda _model, _facts: raw,
            knowledge_root=tmp_path / "knowledge",
        )

        assert cached is False
        assert advice["headline"] == (
            "[319400] 목표가가 평단 아래이고 60일선도 회복하지 못했다."
        )
        assert any("영문 headline" in note for note in advice["generation_notes"])

    def test_second_attempt_recovers_from_a_malformed_first_response(self, tmp_path):
        calls = []

        def generate(model, facts):
            calls.append(facts)
            return {"verdict": "몰라"} if len(calls) == 1 else _valid_output()

        advice, cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
            knowledge_root=tmp_path / "knowledge",
        )

        assert len(calls) == 2 and cached is False
        assert advice["verdict"] == "REDUCE"
        assert "이전_출력_검증_실패" not in calls[0]
        feedback = calls[1]["이전_출력_검증_실패"]
        assert any("primary_action" in row for row in feedback["수정할_항목"])
        assert advice["generation_notes"][0].startswith("1회차 출력 검증 실패:")

    def test_retry_feedback_lists_the_exact_allowed_case_ids(self, tmp_path):
        calls = []

        def generate(model, facts):
            calls.append(facts)
            if len(calls) == 1:
                return {**_valid_output(), "action_case_id": "invented_case"}
            return _valid_output()

        generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
            knowledge_root=tmp_path / "knowledge",
        )

        issues = calls[1]["이전_출력_검증_실패"]["수정할_항목"]
        assert any("허용 ID=" in row and "SELL_TRIM50" in row for row in issues)
        assert "invented_case" not in calls[1].get("자본제약_액션후보", {})

    def test_thin_first_answer_survives_a_dead_retry_with_the_shortfall_disclosed(self, tmp_path):
        """하한 미달이지만 쓸 수 있는 1회차 답을 재시도 실패로 버리지 않는다(미달 사실은 남긴다)."""
        thin = {**_valid_output(), "strategy": ["20,000 이탈 시 전량 정리"]}
        calls = []

        def generate(model, facts):
            calls.append(model)
            if len(calls) == 1:
                return thin
            raise RuntimeError("connection refused")

        advice, _cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
            knowledge_root=tmp_path / "knowledge",
        )

        assert advice["strategy"] == ["20,000 이탈 시 전량 정리"]
        assert advice["schema_shortfall"] == ["strategy 3개 이상 요구 — 1개"]
        assert any("2회차 호출 실패" in note for note in advice["generation_notes"])

    def test_two_failures_raise_an_honest_error_instead_of_empty_advice(self, tmp_path):
        def broken(model, facts):
            raise RuntimeError("connection refused")

        with pytest.raises(PositionAdviceUnavailable, match="connection refused"):
            generate_position_advice(
                _position(), _review(), analysis=_analysis(), state_dir=tmp_path,
                knowledge_root=tmp_path / "knowledge",
                generate_fn=broken,
            )
        assert not position_advice_path(tmp_path, "319400").exists()

    def test_same_fingerprint_reuses_the_cache_and_force_regenerates(self, tmp_path):
        calls = []

        def generate(model, facts):
            calls.append(facts)
            return _valid_output()

        first, first_cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
            knowledge_root=tmp_path / "knowledge",
        )
        second, second_cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
            knowledge_root=tmp_path / "knowledge",
        )
        forced, forced_cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate, force=True,
            knowledge_root=tmp_path / "knowledge",
        )

        assert first_cached is False and second_cached is True and forced_cached is False
        assert len(calls) == 2  # 캐시 적중 1회는 모델을 부르지 않는다
        assert second["source_fingerprint"] == first["source_fingerprint"] == forced[
            "source_fingerprint"
        ]
        stored = json.loads(
            position_advice_path(tmp_path, "319400").read_text(encoding="utf-8")
        )
        assert stored["verdict"] == "REDUCE" and stored["execution_authority"] == "ADVISORY_ONLY"

    @pytest.mark.parametrize("change", [
        {"avg_entry": Decimal("30000")},
        {"quantity": Decimal("20")},
        {"capital_base": Decimal("1200000")},
        {"available_cash": Decimal("200000")},
    ])
    def test_position_edits_change_the_fingerprint(self, change):
        base = advice_fingerprint(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS, model="m",
        )
        edited_position = _position(**change)
        edited = advice_fingerprint(
            edited_position, _review(edited_position), analysis=_analysis(),
            scenarios=_SCENARIOS, model="m",
        )

        assert base != edited

    def test_new_analysis_or_scenario_or_price_changes_the_fingerprint(self):
        base = advice_fingerprint(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS, model="m",
        )
        fresh_analysis = {**_analysis(), "analysis_id": "analysis_NEW"}
        moved_scenario = ({**_SCENARIOS[0], "stop": 19000.0},)

        assert base != advice_fingerprint(
            _position(), _review(), analysis=fresh_analysis, scenarios=_SCENARIOS, model="m",
        )
        assert base != advice_fingerprint(
            _position(), _review(), analysis=_analysis(), scenarios=moved_scenario, model="m",
        )
        assert base != advice_fingerprint(
            _position(), _review(price="21400"), analysis=_analysis(),
            scenarios=_SCENARIOS, model="m",
        )
        assert base != advice_fingerprint(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS, model="m",
            context={"effective_key_levels": {"support": 20000}},
        )

    def test_prompt_revision_tracks_the_prompt_body(self):
        """판 문자열에 프롬프트 digest 가 붙어 있어야 본문 수정이 곧 캐시 무효화가 된다."""
        assert PROMPT_REVISION.startswith("position_advisor.v7.")
        assert PROMPT_REVISION.endswith(
            hashlib.sha1(SYSTEM_PROMPT.encode("utf-8")).hexdigest()[:8]
        )

    def test_a_new_prompt_revision_regenerates_instead_of_serving_the_old_cache(
        self, tmp_path, monkeypatch
    ):
        """옛 프롬프트로 만든 조언이 새 계약인 척 살아남지 않는다(개정 = 자동 재생성)."""
        calls = []

        def generate(model, facts):
            calls.append(model)
            return _valid_output()

        args = {"analysis": _analysis(), "scenarios": _SCENARIOS,
                "state_dir": tmp_path, "knowledge_root": tmp_path / "knowledge",
                "generate_fn": generate}
        generate_position_advice(_position(), _review(), **args)
        _, cached_same = generate_position_advice(_position(), _review(), **args)
        monkeypatch.setattr(position_advisor, "PROMPT_REVISION", "position_advisor.v9.0badcafe")
        advice, cached_after = generate_position_advice(_position(), _review(), **args)

        assert cached_same is True and cached_after is False and len(calls) == 2
        assert advice["source_fingerprint"].startswith("position_advisor.v9.0badcafe|")

    def test_model_comes_from_env_with_shared_default(self, monkeypatch):
        # 기본값은 리터럴이 아니라 local_llm SSOT 상수 — 모델 교체(2026-09-05 gemma4:12b) 때 테스트가
        # 옛 이름을 고정하고 있으면 SSOT 한 곳만 바꾸는 계약이 깨진다.
        from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL

        monkeypatch.delenv("POSITION_ADVISOR_MODEL", raising=False)
        monkeypatch.delenv("INTERPRETATION_MODEL", raising=False)
        assert resolve_model() == DEFAULT_LOCAL_LLM_MODEL == "gemma4:12b"

        monkeypatch.setenv("INTERPRETATION_MODEL", "qwen2.5:7b")
        assert resolve_model() == "qwen2.5:7b"
        monkeypatch.setenv("POSITION_ADVISOR_MODEL", "llama3.1:8b")
        assert resolve_model() == "llama3.1:8b"
        assert resolve_model("explicit") == "explicit"


# --- Ollama 호출 계약(컨텍스트 절단 방지) --------------------------------------
class TestOllamaCall:
    """실사고(2026-08-02): ``num_ctx`` 를 안 주면 사실 시트가 조용히 잘려 모델이
    ``{"주식명": "현대무벡스"}`` 만 뱉었다(prompt_eval_count 2,050 에서 절단).  창을 명시하고,
    그래도 창에 근접하면 조언을 만들지 않는다 — 절반만 보고 쓴 조언이 정상인 척 나가면 안 된다."""

    def _post(self, monkeypatch, prompt_eval_count):
        seen = {}

        class _Response:
            status_code = 200

            def raise_for_status(self):
                return None

            def json(self):
                return {
                    "message": {"content": json.dumps(_valid_output(), ensure_ascii=False)},
                    "prompt_eval_count": prompt_eval_count,
                }

        def fake_post(url, json=None, timeout=None):  # httpx.post 시그니처 그대로
            seen["options"] = json["options"]
            seen["messages"] = json["messages"]
            seen["format"] = json["format"]
            return _Response()

        monkeypatch.setattr(position_advisor.httpx, "post", fake_post)
        return seen

    def test_context_window_is_explicit_in_every_call(self, monkeypatch):
        seen = self._post(monkeypatch, prompt_eval_count=4333)

        raw = position_advisor._default_generate("qwen2.5:14b", _sheet().facts)

        assert seen["options"]["num_ctx"] == 20480  # 전 호출 동일 창(절단·Ollama 재적재 재발 차단)
        assert seen["messages"][0]["content"] == SYSTEM_PROMPT
        assert "headline은 반드시 정확히 [319400]" in seen["messages"][1]["content"]
        assert seen["format"]["type"] == "object"
        assert set(seen["format"]["required"]) >= {"primary_action", "action_case_id"}
        assert raw["verdict"] == "REDUCE"

    def test_context_window_expands_for_large_realistic_company_packet(self, monkeypatch):
        seen = self._post(monkeypatch, prompt_eval_count=11_000)
        facts = {
            **_sheet().facts,
            "공통_기업판단_패킷": {"company_facts": "공시·재무·수급 근거" * 750},
        }

        position_advisor._default_generate("qwen2.5:14b", facts)

        assert seen["options"]["num_ctx"] == 22528

    def test_a_prompt_that_fills_the_window_fails_loudly(self, monkeypatch):
        self._post(monkeypatch, prompt_eval_count=19_000)  # 운영 창의 응답 reserve 침범

        with pytest.raises(RuntimeError, match="컨텍스트 창"):
            position_advisor._default_generate("qwen2.5:14b", _sheet().facts)


# --- 데스크 화면 배선(§3-O 생산자 키 ↔ 소비자) ---------------------------------
class TestDeskConsumerWiring:
    """새 필드를 만들어 놓고 화면이 안 읽는 경로 차단 — 조언은 화면까지 가야 완결이다."""

    def _desk_html(self) -> str:
        path = Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
        return path.read_text(encoding="utf-8")

    def test_desk_renders_every_field_the_advisor_produces(self):
        html = self._desk_html()
        advice = validate_advice(_valid_output(), _sheet())

        for key in ("averaging_down", "stop_adjustment", "doctrine_notes",
                    "math_mismatch", "schema_shortfall", "position_math", "strategy"):
            assert key in advice, f"{key} 가 조언 payload 에 없다"
            assert f"a.{key}" in html, f"desk.html 이 {key} 를 읽지 않는다"

    def test_desk_labels_every_averaging_stance_in_korean(self):
        html = self._desk_html()

        assert "ADVICE_AVG_KO" in html
        for stance in ("YES_NOW:", "YES_AT_LEVEL:", "NO:", "CONDITIONAL:"):
            assert stance in html

    def test_desk_no_longer_renders_the_retired_drop_filter(self):
        assert "house_rule_filtered" not in self._desk_html()

    def test_desk_collects_capital_and_uses_the_real_kr_or_us_market(self):
        html = self._desk_html()

        assert 'id="mpEquity"' in html and 'id="mpCash"' in html
        assert "현재 총 운용자산" in html and "보유 평가액+현금" in html
        assert "가용 현금은 현금을 포함한 현재 총 운용자산보다 클 수 없습니다" in html
        assert "capital_base:equityText" in html and "available_cash:cashText" in html
        assert "market:marketOf(code)" in html
        assert "market:'KR'" not in html[html.index("function saveManual"):][:700]
        assert "ADVICE_PRIMARY_KO" in html
        assert "ADVICE_DIRECTION_KO" in html and "actionMoney" in html
        for action in (
            "AVERAGE_DOWN:", "PYRAMID:", "HOLD:", "TRIM:", "TAKE_PROFIT:",
            "STOP_LOSS:", "EXIT:",
        ):
            assert action in html

    def test_desk_distinguishes_company_research_from_holding_action(self):
        html = self._desk_html()

        assert "['research','카이브로스 리서치'],['sum','요약']" in html
        assert "companyResearchTabHtml" in html
        assert "무포지션 기업 판단" in html
        assert "내 포지션 AI 액션" in html
        assert "내 평단·수량·자본에 따른 행동" in html
        assert "quote_poll." in html and "애프터마켓" in html
        assert "loadManualReview(code, true)" in html
        assert "restoreManualInputDraft(draft)" in html

    def test_position_llm_progress_persists_and_deterministic_math_is_collapsed(self):
        html = self._desk_html()

        assert "AI가 참고하는 시스템 계산 근거 보기" in html
        assert "기계적 레벨 상태 · LLM 액션 아님" in html
        assert "로컬 LLM 응답 대기 중" in html and "+elapsed+'초</span>" in html
        assert "_adviceStatus.phase==='llm'" in html  # 같은 종목 중복 요청 차단
        assert "AI 최종 판단 실패" in html and "다시 시도" in html
        assert "저장 후 AI 최종 판단" in html


# --- 대시보드 라우트 -----------------------------------------------------------
@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


@pytest.fixture
def snapshot_path(tmp_path):
    path = tmp_path / "observe" / "surface_snapshot.json"
    write_json(path, {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-08-01T22:16:54+00:00",
        "company_analysis": {"status": "VALID", "count": 1, "items": [{
            "symbol": "319400", "market": "KR",
            "quick": {"market_snapshot": {"price": 21300.0,
                                          "price_as_of": "2026-08-01T22:16:54+00:00"}},
            "full": _analysis(),
        }]},
    })
    return path


def _client(dirs, snapshot_path, tmp_path, advice_fn=None):
    state_dir, log_dir = dirs
    # 실제 319400 케이스와 같게 봇 시나리오 좌표(손절 20,000 · 목표 22,050)를 큐에 둔다 —
    # 조언이 보는 목표는 운영자 입력이 아니라 봇이 계산한 좌표다.
    write_json(scenario_queue_path(state_dir), {
        "version": 1, "cooldowns": {},
        "records": [{"symbol": "319400", **_SCENARIOS[0]}],
    })
    return TestClient(create_app(
        state_dir, log_dir,
        candidates_dir=tmp_path / "candidates",
        surface_snapshot_path=snapshot_path,
        position_advice_fn=advice_fn,
    ))


class TestAdviceRoute:
    def _save(self, client):
        return client.post("/api/position/manual", json={
            "symbol": "319400", "avg_entry": "34000", "quantity": "19",
            "capital_base": "1000000", "available_cash": "300000",
        })

    def test_advice_route_rejects_stale_expected_analysis_revision(
        self, dirs, snapshot_path, tmp_path
    ):
        called = []

        def fake(*args, **kwargs):
            called.append((args, kwargs))
            raise AssertionError("stale revision must not reach the LLM")

        client = _client(dirs, snapshot_path, tmp_path, advice_fn=fake)
        assert self._save(client).status_code == 200

        response = client.post("/api/position/manual/advice", json={
            "symbol": "319400", "expected_analysis_id": "old-analysis-id",
        })

        assert response.status_code == 409
        assert response.json()["error_code"] == "ANALYSIS_REVISION_MISMATCH"
        assert called == []

    def test_advice_route_returns_the_generated_plan_with_receipts(
        self, dirs, snapshot_path, tmp_path
    ):
        seen = {}

        def fake(position, review, **kwargs):
            seen["symbol"] = position.symbol
            seen["analysis"] = kwargs["analysis"]
            seen["pnl_at_target_pct"] = review.pnl_at_target_pct
            return {
                **_valid_output(), "model": "qwen2.5:14b", "elapsed_sec": 87.27,
                "generated_at_utc": "2026-08-01T22:47:01+00:00",
                "execution_authority": "ADVISORY_ONLY",
            }, False

        client = _client(dirs, snapshot_path, tmp_path, advice_fn=fake)
        self._save(client)
        response = client.post("/api/position/manual/advice", json={"symbol": "319400"})
        body = response.json()

        assert response.status_code == 200 and body["ok"] is True
        assert body["cached"] is False and body["model"] == "qwen2.5:14b"
        assert body["elapsed_sec"] == 87.27
        assert body["generated_at"] == "2026-08-01T22:47:01+00:00"
        assert body["execution_authority"] == "ADVISORY_ONLY"
        assert body["advice"]["verdict"] == "REDUCE"
        # 조언은 판정과 **같은 입력**을 본다: 회복 수학과 저장된 분석 full view 가 그대로 넘어간다.
        assert seen["symbol"] == "319400"
        assert seen["pnl_at_target_pct"] == Decimal("-35.15")
        assert seen["analysis"]["identity"]["name"] == "현대무벡스"

    def test_advice_without_a_saved_holding_is_404(self, dirs, snapshot_path, tmp_path):
        client = _client(dirs, snapshot_path, tmp_path, advice_fn=lambda *a, **k: ({}, False))

        response = client.post("/api/position/manual/advice", json={"symbol": "319400"})

        assert response.status_code == 404
        assert response.json()["error"] == "NO_MANUAL_POSITION"

    def test_advice_requires_capital_context_before_calling_the_model(
        self, dirs, snapshot_path, tmp_path,
    ):
        called = False

        def fake(*args, **kwargs):
            nonlocal called
            called = True
            return {}, False

        client = _client(dirs, snapshot_path, tmp_path, advice_fn=fake)
        client.post("/api/position/manual", json={
            "symbol": "319400", "avg_entry": "34000", "quantity": "19",
        })

        response = client.post("/api/position/manual/advice", json={"symbol": "319400"})

        assert response.status_code == 409
        assert response.json()["error_code"] == "CAPITAL_CONTEXT_REQUIRED"
        assert called is False

    def test_advice_rejects_impossible_capital_before_calling_the_model(
        self, dirs, snapshot_path, tmp_path,
    ):
        called = False

        def fake(*args, **kwargs):
            nonlocal called
            called = True
            return {}, False

        client = _client(dirs, snapshot_path, tmp_path, advice_fn=fake)
        client.post("/api/position/manual", json={
            "symbol": "319400", "avg_entry": "34000", "quantity": "19",
            "capital_base": "1000", "available_cash": "500",
        })

        response = client.post("/api/position/manual/advice", json={"symbol": "319400"})

        assert response.status_code == 409
        assert response.json()["error_code"] == "CAPITAL_CONTEXT_INCONSISTENT"
        assert response.json()["capital_receipt"]["minimum_capital"] == "405200.0"
        assert called is False

    def test_advice_requires_full_company_analysis_before_calling_the_model(
        self, dirs, snapshot_path, tmp_path,
    ):
        client = _client(dirs, snapshot_path, tmp_path, advice_fn=lambda *a, **k: ({}, False))
        write_json(snapshot_path, {
            "schema_version": "surface_snapshot.v1",
            "generated_at_utc": "2026-08-01T22:16:54+00:00",
            "company_analysis": {"status": "VALID", "count": 1, "items": [{
                "symbol": "319400", "market": "KR",
                "quick": {"market_snapshot": {
                    "price": 21300.0, "price_as_of": "2026-08-01T22:16:54+00:00",
                }},
            }]},
        })
        self._save(client)

        response = client.post("/api/position/manual/advice", json={"symbol": "319400"})

        assert response.status_code == 409
        assert response.json()["error_code"] == "ANALYSIS_REQUIRED"

    def test_advice_requires_a_symbol(self, dirs, snapshot_path, tmp_path):
        client = _client(dirs, snapshot_path, tmp_path, advice_fn=lambda *a, **k: ({}, False))

        assert client.post("/api/position/manual/advice", json={}).status_code == 400

    def test_dead_model_is_an_honest_error_not_an_empty_advice(
        self, dirs, snapshot_path, tmp_path
    ):
        def unavailable(position, review, **kwargs):
            raise PositionAdviceUnavailable("로컬 LLM(qwen2.5:14b) 조언 생성 실패 — 연결 거부")

        client = _client(dirs, snapshot_path, tmp_path, advice_fn=unavailable)
        self._save(client)

        response = client.post("/api/position/manual/advice", json={"symbol": "319400"})

        assert response.status_code == 502
        assert response.json()["error_code"] == "ADVISOR_UNAVAILABLE"
        assert "연결 거부" in response.json()["error"]

    def test_force_flag_reaches_the_producer(self, dirs, snapshot_path, tmp_path):
        seen = {}

        def fake(position, review, **kwargs):
            seen["force"] = kwargs["force"]
            return {**_valid_output(), "model": "m"}, False

        client = _client(dirs, snapshot_path, tmp_path, advice_fn=fake)
        self._save(client)
        client.post("/api/position/manual/advice", json={"symbol": "319400", "force": True})

        assert seen["force"] is True

    def test_advice_route_holds_no_order_capability(self, dirs, snapshot_path, tmp_path):
        """조언 lane 도 파일 하나만 쓴다 — 주문/취소 라우트는 존재하지 않는다."""
        client = _client(dirs, snapshot_path, tmp_path, advice_fn=lambda *a, **k: ({}, False))

        assert client.post("/api/position/manual/advice/order").status_code == 404
        assert client.get("/api/position/manual/advice").status_code == 405
