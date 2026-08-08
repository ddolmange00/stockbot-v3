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
from trade.application import position_advisor
from trade.application.position_advisor import (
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
from trade.application.review_external_position import review_manual_position
from trade.infra.manual_positions import ManualPosition
from trade.shared.paths import position_advice_path, scenario_queue_path
from trade.shared.utils.atomic_json import write_json

from dashboard.app import create_app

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
        "conviction": 4,
        "headline": "목표 22,050 에 도달해도 평단 대비 -35.15% 로 손실이 확정되는 구조다.",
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
        # 시뮬레이션 안내문은 물타기를 **말리지 않는다** — 권하려면 이 수치로 계획을 쓰라고 요구한다
        # (구 "권유가 아니다" 문구가 조언 자체를 위축시키던 것을 대표님 2026-08-02 지시로 교체).
        usage = facts["추가매수_시뮬레이션"]["사용법"]
        assert "가격·수량 계획" in usage and "계획 없는 물타기" in usage
        assert "권유가 아니다" not in usage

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

    @pytest.mark.parametrize("mutation", [
        {"verdict": "BUY_MORE"},                  # enum 밖
        {"verdict": None},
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
    def test_second_attempt_recovers_from_a_malformed_first_response(self, tmp_path):
        calls = []

        def generate(model, facts):
            calls.append(model)
            return {"verdict": "몰라"} if len(calls) == 1 else _valid_output()

        advice, cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
        )

        assert len(calls) == 2 and cached is False
        assert advice["verdict"] == "REDUCE"
        assert advice["generation_notes"] == [
            "1회차 출력이 스키마(verdict·확신·물타기 판단)를 만족하지 못했다"
        ]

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
        )
        second, second_cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate,
        )
        forced, forced_cached = generate_position_advice(
            _position(), _review(), analysis=_analysis(), scenarios=_SCENARIOS,
            state_dir=tmp_path, generate_fn=generate, force=True,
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

    def test_prompt_revision_tracks_the_prompt_body(self):
        """판 문자열에 프롬프트 digest 가 붙어 있어야 본문 수정이 곧 캐시 무효화가 된다."""
        assert PROMPT_REVISION.startswith("position_advisor.v3.")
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
                "state_dir": tmp_path, "generate_fn": generate}
        generate_position_advice(_position(), _review(), **args)
        _, cached_same = generate_position_advice(_position(), _review(), **args)
        monkeypatch.setattr(position_advisor, "PROMPT_REVISION", "position_advisor.v9.0badcafe")
        advice, cached_after = generate_position_advice(_position(), _review(), **args)

        assert cached_same is True and cached_after is False and len(calls) == 2
        assert advice["source_fingerprint"].startswith("position_advisor.v9.0badcafe|")

    def test_model_comes_from_env_with_a_14b_default(self, monkeypatch):
        monkeypatch.delenv("POSITION_ADVISOR_MODEL", raising=False)
        monkeypatch.delenv("INTERPRETATION_MODEL", raising=False)
        assert resolve_model() == "qwen2.5:14b"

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
            return _Response()

        monkeypatch.setattr(position_advisor.httpx, "post", fake_post)
        return seen

    def test_context_window_is_explicit_in_every_call(self, monkeypatch):
        seen = self._post(monkeypatch, prompt_eval_count=4333)

        raw = position_advisor._default_generate("qwen2.5:14b", _sheet().facts)

        assert seen["options"]["num_ctx"] == 8192  # 기본값에 맡기지 않는다(절단 사고 재발 차단)
        assert seen["messages"][0]["content"] == SYSTEM_PROMPT
        assert raw["verdict"] == "REDUCE"

    def test_a_prompt_that_fills_the_window_fails_loudly(self, monkeypatch):
        self._post(monkeypatch, prompt_eval_count=7900)  # 8192 의 90% 초과

        with pytest.raises(RuntimeError, match="컨텍스트 창"):
            position_advisor._default_generate("qwen2.5:14b", _sheet().facts)


# --- 데스크 화면 배선(§3-O 생산자 키 ↔ 소비자) ---------------------------------
class TestDeskConsumerWiring:
    """새 필드를 만들어 놓고 화면이 안 읽는 경로 차단 — 조언은 화면까지 가야 완결이다."""

    def _desk_html(self) -> str:
        path = Path(__file__).resolve().parents[2] / "dashboard" / "templates" / "desk.html"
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
        })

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
