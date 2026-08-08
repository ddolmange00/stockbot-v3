"""보유 종목 1건에 대한 월가 포지션 데스크급 조언 — 사실 조립(우리) + 해석(로컬 LLM Advisor).

대표님 2026-08-02: *"포지션 관리 조언이 너무 형편없다… 평단이 목표가보다 위에 있어도 보유하라고.
진짜 월가에서 해줄법한 조언이 필요해. 평단·수량을 입력받고 그 종목 데이터 전부를 입력으로 LLM이
주어진 형식으로 답변하게 하자."*  실사례 = 평단 34,000 · 현재가 21,300(-37%) · 봇 목표 22,050 인
보유에 "보유 유지"만 나갔다(목표에 도달해도 -35%).

이 모듈의 분업이 그 실패의 근본 수리다.

* **산수는 전부 우리가 한다.**  손익률·본전까지 필요한 상승률·목표 도달 시 손익·물타기 시뮬레이션·
  R 구조를 :mod:`trade.application.review_external_position` 의 회복 수학과 여기 :func:`_scale_in_cases`
  가 계산해 **문자열 수치로** 프롬프트에 싣는다.  LLM 은 "왜"·"그래서"·"그러면 어떻게"만 쓴다
  (실측 근거: 같은 판단 과제에서 7b=1/8 · 14b=7/8 — 14b 도 8번 중 1번은 기계적 비교를 틀린다).
* **출력은 고정 JSON 스키마**(:data:`_VERDICTS` · 한국어).  구조화 출력만 요구하는 단독 턴이며 도구
  호출을 같은 턴에 섞지 않는다(두 요구가 서로를 죽이는 실측 실패 모드 회피).
* **하우스 불변식은 표기할 뿐 조언을 지우지 않는다** (대표님 2026-08-02 2차 지시: *"어줍잖은
  우리만의 필터에 걸려서 폭넓고 핵심적인 조언이 막히면 어캐"*).  구 ``house_rule_filtered`` 드롭
  필터는 폐기했다 — 손절 하향 제안처럼 봇 불변식과 긴장이 있는 항목도 **원문 그대로 싣고**
  ``doctrine_notes`` 에 "⚠ …" 표기만 붙인다(판단은 운영자 몫).  우리가 준 수치와 어긋나는 %도 같은
  방식으로 ``math_mismatch`` 플래그다 — 조언이 조용히 다듬어진 것처럼 보이지 않게(§3-O 조용한 폴백
  금지).  드롭 필터의 실제 피해: 1차 실가동에서 "추가 매수는 권장하지 않음"이 물타기 제안으로
  오분류돼 사라졌다.
* **물타기 판단은 회피할 수 없다.**  ``averaging_down.stance``
  (:data:`_AVERAGING_STANCES` — 지금 타라/이 가격에서 타라/타지 마라/조건부)는 필수 필드이고, YES
  계열은 가격·수량 ``plan`` 을 함께 요구한다 — 충동 물타기와 계획 물타기를 가르는 것은 어휘가 아니라
  **계획의 유무**다(원 독트린 = 무계획 물타기만 금지 · 계획된 사다리·불타기는 허용).
  ``stop_adjustment`` 는 "손절을 어디로 옮길지"를 한 문장으로 받는다(상향은 독트린 정합).
* **권한 경계 불변**: 산출은 ``ADVISORY_ONLY`` 조언 텍스트다.  주문 수량·주문 유형·집행 지시를
  담지 않으며 어떤 주문 경로도 이 파일을 읽지 않는다(architecture.md — LLM = Advisor, 최종 주문권자
  아님).

Ollama 클라이언트 관례(엔드포인트·모델 기본값·저온 JSON 모드)는 이미 있는
:mod:`trade.observe.market_context.interpretation_brief` 를 **그대로 재사용**한다(사본 금지).
다만 컨텍스트 창(:data:`_NUM_CTX`)만은 여기서 명시한다 — 이 사실 시트는 4천 토큰대라 기본값에
맡기면 조용히 잘린다(실측 근거는 상수 주석).
"""
from __future__ import annotations

import hashlib
import json
import logging
import os
import re
import time
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from decimal import ROUND_DOWN, ROUND_HALF_UP, Decimal
from pathlib import Path
from typing import Any

import httpx

from trade.application.knowledge_base import (  # KN-2 지식 주입(프롬프트 자료 블록까지 · 권한 무변경)
    DEFAULT_CHAR_BUDGET,
    DEFAULT_TOP_N,
    attach_knowledge,
    knowledge_fingerprint,
    search_knowledge,
)
from trade.application.review_external_position import (
    ManualPositionReview,
    breakeven_gain_needed_pct,
    pnl_pct_at_price,
)
from trade.infra.manual_positions import ManualPosition
from trade.observe.market_context.interpretation_brief import (
    _DEFAULT_MODEL,  # 로컬 LLM 기본 모델 SSOT(qwen2.5:14b) — 사본 금지
    _OLLAMA_URL,  # /api/chat 엔드포인트 SSOT
)
from trade.shared.contracts.company_analysis import (
    ConsensusOpinion,
    summarize_consensus_targets,
)
from trade.shared.paths import position_advice_path
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.text_hygiene import injection_reason  # 오염 검출 SSOT
from trade.shared.utils.time_utils import utc_now_iso

logger = logging.getLogger(__name__)

_TIMEOUT_SEC = 600.0   # 로컬 14b 생성 여유(모델 로드 + 4천 토큰대 프롬프트 평가).  실측 2026-08-02:
                       # num_ctx=8192 로 프롬프트 4,333 토큰 평가 + 생성에 172s.  운영자가 화면에서
                       # 누르는 동기 호출이라 배치(900s)보다 짧게 두고, 스왑 여유만 남긴다.
# Ollama 컨텍스트 창을 **명시**한다.  기본값에 맡기면 이 사실 시트가 조용히 잘린다 — 실측
# (2026-08-02, 319400): 옵션 없이 부르면 prompt_eval_count 가 2,050 에서 끊기고 모델이
# `{"주식명": "현대무벡스"}` 만 뱉었다(1.7s).  같은 입력에 num_ctx=8192 를 주면 4,333 토큰 전부가
# 평가되고 정상 스키마가 나온다.  잘린 프롬프트는 "스키마를 못 맞춘 모델"처럼 보이지만 실제로는
# 우리가 사실을 절반만 보낸 것이라, 아래 하한 검사로 다시 잘리는 순간 실패시킨다(§3-O 조용한 폴백 금지).
_NUM_CTX = 8192
_CTX_ALERT_RATIO = 0.9  # 프롬프트가 창의 90% 를 넘으면 절단 위험 — 조용히 진행하지 않는다
_MAX_FIELD = 600       # 항목당 클램프(폭주 방지)
_MAX_ITEMS = 8         # 리스트 필드 상한
_MIN_POSITION_MATH = 3  # 프롬프트가 요구하는 하한(재시도 트리거 — 미달이면 사실을 payload 에 남긴다)
_MIN_STRATEGY = 3
_PCT_TOLERANCE = Decimal("0.5")  # 우리가 준 %와 LLM 이 인용한 % 의 허용 오차(%p)

_VERDICTS = (
    "HOLD", "REDUCE", "EXIT", "PARTIAL_EXIT", "HOLD_WITH_TIGHTER_STOP", "REBUILD_PLAN",
)
# 물타기 판단 stance — 매 조언마다 하나를 강제로 고르게 한다("지켜본다"로 회피 불가).
_AVERAGING_STANCES = ("YES_NOW", "YES_AT_LEVEL", "NO", "CONDITIONAL")
_PLANNED_STANCES = ("YES_NOW", "YES_AT_LEVEL")  # 계획(가격·수량) 없이는 성립하지 않는 stance

# 물타기 시뮬레이션 케이스(기존 보유 수량 대비 추가 매수 비율).  물타기를 권할지 말지는 조언자가
# 판단하고, 이 표는 그 판단을 **수치로 쓰게** 하는 재료다(새 평단·본전 요구 상승률·목표 도달 손익).
_SCALE_IN_RATIOS = (Decimal("0.25"), Decimal("0.50"))


class PositionAdviceUnavailable(RuntimeError):
    """조언을 생성하지 못했다.  사유를 그대로 들고 올라간다(빈 조언으로 위장하지 않는다)."""


# ── 숫자 표기(프롬프트 입력 전용) ─────────────────────────────────────────────
def _money(value: Decimal | None) -> str | None:
    if value is None:
        return None
    quantized = (
        value.quantize(Decimal("1"))
        if value == value.to_integral_value()
        else value.quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)
    )
    return f"{quantized:,}"


def _pct_text(value: Decimal | None) -> str | None:
    return None if value is None else f"{value.quantize(Decimal('0.01'), rounding=ROUND_HALF_UP)}%"


def _dec(value: object) -> Decimal | None:
    """JSON 수치/문자열 → Decimal.  None/비수치/NaN/Inf = None(위장 금지)."""
    if value is None or isinstance(value, bool):
        return None
    if isinstance(value, Decimal):
        return value if value.is_finite() else None
    if not isinstance(value, (int, float, str)):
        return None
    try:
        parsed = Decimal(str(value).strip())
    except (ArithmeticError, ValueError):
        return None
    return parsed if parsed.is_finite() else None


def _round2(value: Decimal) -> Decimal:
    return value.quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)


def _section(payload: Mapping[str, Any] | None, key: str) -> Mapping[str, Any] | None:
    value = payload.get(key) if isinstance(payload, Mapping) else None
    return value if isinstance(value, Mapping) else None


def _rows(payload: Mapping[str, Any] | None, key: str) -> list[Mapping[str, Any]]:
    value = payload.get(key) if isinstance(payload, Mapping) else None
    return [row for row in value if isinstance(row, Mapping)] if isinstance(value, list) else []


# ── 물타기 시뮬레이션 (참고 수치 · 권유 아님) ──────────────────────────────────
@dataclass(frozen=True)
class ScaleInCase:
    """현재가에서 기존 수량의 ``ratio`` 만큼 더 샀을 때의 새 평단과 회복 요구치."""

    ratio: Decimal
    add_quantity: Decimal
    add_cost: Decimal
    new_avg_entry: Decimal
    new_breakeven_gain_needed_pct: Decimal | None
    pnl_at_target_pct: Decimal | None

    def to_facts(self) -> dict[str, Any]:
        return {
            "추가매수_비율": f"기존 수량의 {(self.ratio * 100).quantize(Decimal('1'))}%",
            "추가_주수": _money(self.add_quantity),
            "추가_투입금": _money(self.add_cost),
            "새_평단": _money(self.new_avg_entry),
            "새_평단까지_필요_상승률": _pct_text(self.new_breakeven_gain_needed_pct),
            "목표_도달시_손익률": _pct_text(self.pnl_at_target_pct),
        }


def _scale_in_cases(
    *,
    avg_entry: Decimal,
    quantity: Decimal,
    current_price: Decimal | None,
    target: Decimal | None,
) -> tuple[tuple[ScaleInCase, ...], tuple[str, ...]]:
    """현재가에서 25%/50% 추가 매수 시 새 평단·회복 요구치.  산출 불가 사유는 문자열로 돌려준다.

    추가 주수는 **정수 주**로 내림한다(국내 현물은 소수 주가 없다).  1주 미만이면 그 케이스는
    만들지 않고 사유를 남긴다 — 없는 케이스를 0 으로 채우지 않는다.
    """
    if current_price is None or current_price <= 0:
        return (), ("현재가를 확인하지 못해 추가매수 시뮬레이션을 계산하지 않았다.",)
    cases: list[ScaleInCase] = []
    notes: list[str] = []
    for ratio in _SCALE_IN_RATIOS:
        add_qty = (quantity * ratio).quantize(Decimal("1"), rounding=ROUND_DOWN)
        label = (ratio * 100).quantize(Decimal("1"))
        if add_qty <= 0:
            notes.append(f"보유 수량이 적어 {label}% 추가매수가 1주 미만이다(시뮬레이션 생략).")
            continue
        add_cost = current_price * add_qty
        new_qty = quantity + add_qty
        new_avg = _round2((avg_entry * quantity + add_cost) / new_qty)
        cases.append(ScaleInCase(
            ratio=ratio,
            add_quantity=add_qty,
            add_cost=add_cost,
            new_avg_entry=new_avg,
            new_breakeven_gain_needed_pct=breakeven_gain_needed_pct(new_avg, current_price),
            pnl_at_target_pct=pnl_pct_at_price(new_avg, target),
        ))
    return tuple(cases), tuple(notes)


# ── 컨센서스(정직화된 요약) ───────────────────────────────────────────────────
def consensus_facts(consensus: Mapping[str, Any] | None) -> dict[str, Any] | None:
    """저장된 컨센서스 섹션 → 표본·최신성을 숨기지 않는 요약.

    저장본의 요약 필드를 그대로 믿지 않고 **원 의견 행에서 다시 계산한다**
    (:func:`~trade.shared.contracts.company_analysis.summarize_consensus_targets` — 같은 함수를
    producer 도 쓴다).  최신성 창 필드가 없던 시절에 저장된 분석도 이 경로에서 정직해진다.
    행을 파싱하지 못하면 저장된 요약을 쓰되 "재계산 실패" 사실을 함께 싣는다.
    """
    if not isinstance(consensus, Mapping):
        return None
    window_end = consensus.get("window_end")
    try:
        opinions = tuple(
            ConsensusOpinion.from_dict(row) for row in _rows(consensus, "opinions")
        )
        summary = (
            summarize_consensus_targets(opinions, window_end=window_end)
            if opinions and isinstance(window_end, str)
            else None
        )
    except (TypeError, ValueError):
        summary = None  # 계약 위반 행 = 재계산 포기(사실을 아래에서 그대로 밝힌다)
    recent = [
        {
            "발표일": row.get("date"),
            "증권사": row.get("firm"),
            "의견": row.get("opinion"),
            "목표주가": _money(_dec(row.get("target_price"))) or "미제시",
        }
        for row in _rows(consensus, "opinions")[:5]
    ]
    if summary is None:
        return {
            "요약_재계산": "실패 — 저장된 요약을 그대로 싣는다(표본·최신성 미확인)",
            "저장된_평균_목표주가": _money(_dec(consensus.get("target_price_avg"))),
            "의견_증권사_수": consensus.get("firm_count"),
            "최근_의견": recent,
        }
    if summary.stale:
        freshness = (
            f"최근 {summary.recency_window_days}일 내 목표가 제시 0건 — 통계를 내지 않았다"
            f"(마지막 목표가 {summary.oldest_date}~{summary.latest_date})."
        )
    else:
        freshness = (
            f"최근 {summary.recency_window_days}일 내 목표가 {summary.sample}건 채택"
            f"({summary.oldest_date}~{summary.latest_date})."
        )
    return {
        "의견_증권사_수": f"{summary.firm_count}개사",
        "목표가_제시_증권사_수": f"{summary.target_firm_count}개사",
        "요약_표본": f"{summary.sample}건",
        "평균_목표주가": _money(_dec(summary.avg)),
        "최고_목표주가": _money(_dec(summary.high)),
        "최저_목표주가": _money(_dec(summary.low)),
        "최신성": freshness,
        "최근_의견": recent,
    }


# ── 사실 시트 조립(순수 함수) ─────────────────────────────────────────────────
_TECHNICAL_KEYS = (
    ("price", "현재가"), ("atr14", "ATR14"), ("rsi14", "RSI14"),
    ("sma5", "5일선"), ("sma20", "20일선"), ("sma60", "60일선"), ("sma120", "120일선"),
    ("sma240", "240일선"), ("bb_lower", "볼린저_하단"), ("bb_upper", "볼린저_상단"),
    ("high_252", "52주_고가"), ("low_252", "52주_저가"),
    ("prior_high", "전일_고가"), ("prior_low", "전일_저가"),
    ("swing_support", "스윙_지지"), ("swing_resistance", "스윙_저항"),
)
_SUPPLY_ZONE_KEYS = (
    ("supply_bucket", "매물대_등급"), ("supply_zone_lo", "매물대_하단"),
    ("supply_zone_hi", "매물대_상단"), ("vp_poc", "거래량_POC"),
    ("vp_val", "밸류에어리어_하단"), ("vp_vah", "밸류에어리어_상단"),
)


@dataclass(frozen=True)
class PositionFactSheet:
    """LLM 입력 사실 전량 + 출력 검증에 쓰는 우리 수치.

    ``checked_pcts`` = 우리가 계산해 넘긴 퍼센트 값 집합.  LLM 이 ``headline``/``position_math`` 에
    쓴 %가 이 집합의 어느 값과도 ±0.5%p 안에서 맞지 않으면 ``math_mismatch`` 로 드러낸다.
    """

    symbol: str
    market: str
    facts: dict[str, Any]
    checked_pcts: tuple[Decimal, ...]


def build_position_fact_sheet(
    position: ManualPosition,
    review: ManualPositionReview,
    *,
    analysis: Mapping[str, Any] | None = None,
    scenarios: Sequence[Mapping[str, Any]] = (),
) -> PositionFactSheet:
    """보유 1건의 사실 시트(순수 함수 · 네트워크 0).

    입력은 이미 만들어져 있는 산출물뿐이다 — 운영자 원장(평단·수량), 공용 결정표가 낸 판정·회복
    수학·제안 좌표(``review``), 저장된 종목 분석 full view(``analysis``), 시나리오 큐 행.  여기서
    새로 계산하는 것은 물타기 시뮬레이션 하나뿐이고 나머지는 **재계산하지 않는다**(같은 값이 두
    곳에서 갈라지지 않도록).
    """
    avg_entry = position.avg_entry
    quantity = position.quantity
    price = review.current_price
    identity = _section(analysis, "identity") or {}
    technicals = _section(analysis, "technicals") or {}

    cases, case_notes = _scale_in_cases(
        avg_entry=avg_entry, quantity=quantity, current_price=price, target=review.target,
    )
    checked: list[Decimal] = [
        value for value in (
            review.unrealized_return_pct,
            review.breakeven_gain_needed_pct,
            review.pnl_at_target_pct,
            pnl_pct_at_price(avg_entry, review.stop),
        ) if value is not None
    ]
    for case in cases:
        checked.extend(
            value for value in (
                case.new_breakeven_gain_needed_pct, case.pnl_at_target_pct, case.ratio * 100,
            ) if value is not None
        )
    rsi = _dec(technicals.get("rsi14"))
    if rsi is not None:
        checked.append(_round2(rsi))
    drawdown = _section(_section(analysis, "derived_metrics"), "drawdown") or {}
    for key in ("drawdown_from_close_pct", "drawdown_from_high_pct"):
        value = _dec(drawdown.get(key))
        if value is not None:
            checked.append(_round2(value))

    facts: dict[str, Any] = {
        "종목": {
            "코드": position.symbol,
            "종목명": identity.get("name"),
            "시장": position.market,
            "섹터": identity.get("sector"),
            "시가총액": _money(_dec(identity.get("market_cap_krw"))),
        },
        "내_포지션": {
            "평단": _money(avg_entry),
            "보유수량": _money(quantity),
            "매입원가": _money(avg_entry * quantity),
            "현재가": _money(price),
            "현재가_기준시각": review.price_as_of,
            "현재가_출처": review.price_source,
            "현재가_지연": "예(마지막으로 아는 값)" if review.price_stale else "아니오",
            "평가금액": _money(None if price is None else price * quantity),
            "평가손익": _money(review.unrealized_pnl),
            "평가손익률": _pct_text(review.unrealized_return_pct),
        },
        "회복_수학": {
            "본전까지_필요_상승률": _pct_text(review.breakeven_gain_needed_pct),
            "적용_손절가": _money(review.stop),
            "손절_도달시_손익률": _pct_text(pnl_pct_at_price(avg_entry, review.stop)),
            "적용_목표가": _money(review.target),
            "목표_도달시_손익률": _pct_text(review.pnl_at_target_pct),
            "R배수": None if review.r_multiple is None else str(_round2(review.r_multiple)),
            "현재가_기준_손익비": None if review.plan.rr is None else str(review.plan.rr),
        },
        "추가매수_시뮬레이션": {
            "사용법": "시스템이 계산한 수치다. 물타기를 권하려면 이 수치로 가격·수량 계획을 세워"
                      " averaging_down.plan 에 써라(금지되는 것은 계획 없는 물타기뿐이다).",
            "케이스": [case.to_facts() for case in cases],
            "산출_불가": list(case_notes),
        },
        "봇_판정": {
            "판정": review.decision.value,
            "사유코드": list(review.reason_codes),
            "반대증거": list(review.counter_evidence),
            "손절_출처": review.plan.stop_source,
            "목표_출처": review.plan.target_source,
            "좌표_산출방식": review.plan.method,
            "근거": list(review.plan.notes),
        },
        "봇_시나리오_큐": [
            {
                "플레이북": row.get("playbook"), "상태": row.get("state"),
                "1차진입": _money(_dec(row.get("entry1"))),
                "2차진입": _money(_dec(row.get("entry2"))),
                "손절": _money(_dec(row.get("stop"))),
                "목표": _money(_dec(row.get("target"))),
                "거래일": row.get("trading_date"),
            }
            for row in scenarios if isinstance(row, Mapping)
        ],
        "추세_컨텍스트": review.trend,
        "기술_지표": {
            label: _money(_dec(technicals.get(key)))
            for key, label in _TECHNICAL_KEYS if _dec(technicals.get(key)) is not None
        },
        "매물대_구조": {
            label: (
                technicals.get(key) if key == "supply_bucket"
                else _money(_dec(technicals.get(key)))
            )
            for key, label in _SUPPLY_ZONE_KEYS if technicals.get(key) is not None
        },
        "고점_대비_낙폭": {
            "고점": _money(_dec(drawdown.get("peak_high"))),
            "고점일": drawdown.get("peak_high_date"),
            "종가기준_낙폭": _pct_text(_dec(drawdown.get("drawdown_from_close_pct"))),
            "고가기준_낙폭": _pct_text(_dec(drawdown.get("drawdown_from_high_pct"))),
        } if drawdown else None,
        "수급_최근30일": _investor_flow_facts(_section(analysis, "investor_flow")),
        "공매도_대차": _short_flow_facts(_section(analysis, "short_flow")),
        "애널리스트_컨센서스": consensus_facts(_section(analysis, "consensus")),
        "밸류에이션": _valuation_facts(_section(analysis, "valuation")),
        "최근_실적": _financial_facts(_rows(analysis, "financial_periods")),
        "최근_뉴스": [
            {"제목": row.get("title"), "시각": row.get("published_at")}
            for row in _rows(analysis, "news")[:3]
        ],
        "데이터_결손": (
            list(analysis.get("missing_capabilities") or [])
            if isinstance(analysis, Mapping) else ["종목 분석 없음 — [분석] 미실행"]
        ),
    }
    return PositionFactSheet(
        symbol=position.symbol,
        market=position.market,
        facts=facts,
        checked_pcts=tuple(dict.fromkeys(_round2(value) for value in checked)),
    )


def _investor_flow_facts(flow: Mapping[str, Any] | None) -> dict[str, Any] | None:
    """일별 투자자 순매수 → 최근 30거래일·5거래일 합계(주).  결측일은 합계에서 제외한다."""
    rows = _rows(flow, "rows")
    if not rows:
        return None
    window = rows[-30:]

    def _sum(subset: list[Mapping[str, Any]], key: str) -> Decimal | None:
        values = [_dec(row.get(key)) for row in subset]
        present = [value for value in values if value is not None]
        return sum(present, Decimal(0)) if present else None

    return {
        "기간": f"{window[0].get('date')}~{window[-1].get('date')} ({len(window)}거래일)",
        "외국인_순매수_주": _money(_sum(window, "foreign_net_qty")),
        "기관_순매수_주": _money(_sum(window, "institution_net_qty")),
        "개인_순매수_주": _money(_sum(window, "individual_net_qty")),
        "연기금_순매수_주": _money(_sum(window, "pension_net_qty")),
        "최근5거래일_외국인_주": _money(_sum(window[-5:], "foreign_net_qty")),
        "최근5거래일_기관_주": _money(_sum(window[-5:], "institution_net_qty")),
    }


def _short_flow_facts(short_flow: Mapping[str, Any] | None) -> dict[str, Any] | None:
    sale_rows = _rows(short_flow, "sale_rows")
    loan_rows = _rows(short_flow, "loan_rows")
    if not sale_rows and not loan_rows:
        return None
    facts: dict[str, Any] = {}
    if sale_rows:
        last = sale_rows[-1]
        ratios = [_dec(row.get("short_volume_ratio_pct")) for row in sale_rows[-5:]]
        present = [value for value in ratios if value is not None]
        facts.update({
            "공매도_기준일": last.get("date"),
            "공매도_비중": _pct_text(_dec(last.get("short_volume_ratio_pct"))),
            "최근5일_평균_공매도_비중": _pct_text(
                _round2(sum(present, Decimal(0)) / len(present)) if present else None
            ),
            "누적_공매도_비중": _pct_text(_dec(last.get("accum_short_ratio_pct"))),
        })
    if loan_rows:
        last_loan = loan_rows[-1]
        facts.update({
            "대차_기준일": last_loan.get("date"),
            "대차잔고_주": _money(_dec(last_loan.get("balance_qty"))),
            "대차잔고_증감_주": _money(_dec(last_loan.get("balance_change_qty"))),
        })
    return facts


def _valuation_facts(valuation: Mapping[str, Any] | None) -> dict[str, Any] | None:
    if not isinstance(valuation, Mapping):
        return None
    return {
        "EPS": _money(_dec(valuation.get("eps"))),
        "PER": _money(_dec(valuation.get("per"))),
        "PBR": _money(_dec(valuation.get("pbr"))),
        "BPS": _money(_dec(valuation.get("bps"))),
    }


def _financial_facts(periods: list[Mapping[str, Any]]) -> list[dict[str, Any]]:
    return [
        {
            "기간": row.get("period"),
            "매출": _money(_dec(row.get("revenue"))),
            "영업이익": _money(_dec(row.get("operating_profit"))),
            "순이익": _money(_dec(row.get("net_income"))),
            "매출_YoY": _pct_text(_dec(row.get("revenue_yoy_pct"))),
            "영업이익_YoY": _pct_text(_dec(row.get("operating_profit_yoy_pct"))),
        }
        for row in periods[:2]
    ]


# ── 프롬프트 ────────────────────────────────────────────────────────────────
SYSTEM_PROMPT = f"""당신은 월가 헤지펀드의 포지션 데스크를 총괄하는 시니어 포트폴리오 매니저다.
상대는 고객이 아니라 **같은 데스크에 앉은 운영자 본인**이다. 컴플라이언스 화법·면피성 완충 문구
없이, 트레이딩 플로어에서 동료에게 말하듯 결론부터 말하라.

아래 JSON 은 그가 실제로 들고 있는 한국 주식 1종목의 사실 전량이다: 평단·수량, 우리가 이미 계산해
둔 수학(회복_수학·추가매수_시뮬레이션), 봇 판정과 좌표, 기술 지표·매물대·수급·공매도·컨센서스·
밸류에이션·뉴스. 임무는 이 포지션을 **지금 어떻게 할 것인가**를 냉정하게 판단하고, 가격 조건이 붙은
실행 계획을 주는 것이다.

말하는 방식:
- 결론 먼저, 짧게. 위로하지 마라. 목표가에 도달해도 손실이면 그 사실을 headline 첫 문장에 써라.
  "장기적으로 회복될 것" 같은 근거 없는 낙관·격려·완충 표현 금지.
- **주저하지 마라.** 물 탈 자리면 물을 타라고, 손절이 느슨하면 어느 가격까지 올릴지 못박아,
  가망이 없으면 전량 정리하라고, 추세가 살아 있으면 불타기로 늘리라고 그대로 써라. "상황을
  지켜본다"·"신중히 접근한다" 같은 무내용 문장은 조언이 아니다.
- 다만 추가 매수(물타기·불타기)를 권하려면 **반드시 가격과 수량 계획으로** 써라 — 충동 물타기와
  계획 물타기를 가르는 것은 오직 계획의 유무다. "지금 더 사라"만 쓰면 그건 충동이다. 어느 가격에서
  기존 수량의 몇 %를 사서 새 평단이 얼마가 되는지까지 '추가매수_시뮬레이션' 수치로 써라.
- 손절은 올리는 방향이 원칙이다(봇 불변식: 손절은 올릴 수만 있다). 넓히는 편이 정말 옳다고
  판단하면 쓰되 이유를 밝혀라 — 우리는 그 항목을 지우지 않고 불변식과 어긋난다고 표시만 한다.

사실 규칙:
1. 입력에 없는 수치·사실·뉴스를 만들지 마라. 모르는 것은 "입력에 없음"이라고 써라. 데이터_결손 에
   있는 축은 근거로 쓰지 마라.
2. 산수를 새로 하지 마라 — 필요한 숫자는 '내_포지션'·'회복_수학'·'추가매수_시뮬레이션' 에 이미
   계산돼 있다. 그 숫자를 그대로 인용하라.
3. 이 조언은 자문 전용이며 주문을 내지 않는다. 주문 수량·주문 유형·집행 지시(시장가 매수 등)를 쓰지
   마라 — 운영자가 직접 판단해 손으로 집행한다.
4. strategy 의 각 항목은 "…하면 …한다" 형태의 조건부 행동이고 입력에 있는 **구체적 가격 숫자**를
   포함해야 한다. 하방 이탈 시 행동·상방 반등 시 행동을 **각각 최소 1개씩** 넣어라.
5. 항목 수 하한을 반드시 지켜라 — position_math 3개 이상, strategy 3개 이상. 2개만 쓴 답은 폐기된다.
6. **문장을 완성해서 써라.** 아래 스키마의 설명문·항목명을 그대로 옮겨 적지 말고, 이 종목의 입력
   숫자를 넣어 그 자리에서 읽히는 문장으로 만들어라. 괄호 안 지시("(지지선)" 같은 자리표시)를
   출력에 남기면 실패다. 다른 종목의 숫자를 기억해 쓰지도 마라 — 숫자는 오직 이번 입력에서 온다.
   비워야 하는 자리는 문장 안에 "null" 이라고 적지 말고 JSON null 값으로 둬라.
7. 출력은 아래 스키마의 JSON 객체 하나만. 모든 문장은 한국어.
{{"verdict": {" 또는 ".join(_VERDICTS)} 중 하나,
 "conviction": 1~5 정수(확신도 — 근거가 얇으면 낮게),
 "headline": "이 포지션의 현실을 1문장으로 냉정하게 요약",
 "position_math": ["불편한 진실을 포함한 숫자 사실 3~5개 — '회복_수학'·'내_포지션' 의 값(목표 도달
   시 손익률·본전까지 필요 상승률·손절 도달 시 손익률)을 인용해 문장으로"],
 "averaging_down": {{
   "stance": "{" / ".join(_AVERAGING_STANCES)} 중 하나 — 지금 물을 탈 자리인가에 대한 당신의 판단.
     YES_NOW=지금 이 가격에 타라 · YES_AT_LEVEL=특정 가격까지 기다렸다 타라 · NO=타지 마라 ·
     CONDITIONAL=조건이 충족되면. 회피하지 말고 반드시 하나 고른다.",
   "reasoning": "그렇게 보는 이유 1~3문장(추세·수급·재무·매물대 근거). NO 면 왜 아닌지.",
   "plan": "YES_NOW/YES_AT_LEVEL 이면 필수 — 매수 가격(또는 조건), 기존 수량 대비 몇 %(또는 몇 주),
     그때의 새 평단, 본전까지 필요 상승률, 추가로 지는 리스크를 '추가매수_시뮬레이션' 수치로 구체적
     으로. NO 면 null"}},
 "stop_adjustment": "손절을 어느 가격으로 옮길지 1문장. 입력의 지지선·손절가 숫자를 직접 써서
   완성하고, 옮길 필요가 없으면 null",
 "strategy": ["가격 조건부 행동 3~6개 — 각 항목에 이 종목의 실제 가격 숫자를 넣어 하방 대응과 상방
   대응을 모두"],
 "risks": ["이 판단이 틀릴 수 있는 위험 2~4개"],
 "invalidation": "이 판단이 무효가 되는 **가격·사실 조건** 1문장(가격 숫자 포함)",
 "checkpoints": ["다음에 확인할 이벤트·데이터 1~3개"]}}"""

# 프롬프트/스키마가 바뀌면 지문이 바뀌어 캐시가 자동 무효화된다(옛 프롬프트로 만든 산출물이 새 계약인
# 척 남아 있는 경로 차단).  손으로 올리는 판(``v3`` — 물타기 판단·손절 조정·독트린 표기 계약)에
# **프롬프트 본문 digest** 를 붙여, 본문을 고치고 판 올리기를 잊어도 구 캐시가 살아남지 못하게 한다
# (digest 입력인 SYSTEM_PROMPT 가 verdict·stance enum 을 f-string 으로 품고 있어 스키마 변경도 같이
# 잡힌다).  출력 정규화·검증 계약을 바꿀 때는 손으로 판을 올린다(프롬프트는 그대로일 수 있으므로).
PROMPT_REVISION = "position_advisor.v3." + hashlib.sha1(
    SYSTEM_PROMPT.encode("utf-8")
).hexdigest()[:8]


def _default_generate(model: str, facts: dict[str, Any]) -> Any:
    """Ollama ``/api/chat``(format=json·저온·컨텍스트 명시) 호출 + 프롬프트 절단 검출.

    ``num_ctx`` 를 명시하지 않으면 사실 시트가 조용히 잘려 모델이 사실을 절반만 보고 답한다
    (:data:`_NUM_CTX` 주석의 실측).  창을 키운 뒤에도 종목에 따라 시트가 더 커질 수 있으므로
    ``prompt_eval_count`` 를 읽어 창의 90% 를 넘으면 **실패시킨다** — 절단된 근거 위에서 만들어진
    그럴듯한 조언이 정상인 척 나가는 것이 가장 나쁜 결과다.
    """
    response = httpx.post(_OLLAMA_URL, json={
        "model": model,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": json.dumps(facts, ensure_ascii=False)},
        ],
        "format": "json",
        "stream": False,
        "options": {"temperature": 0.2, "num_ctx": _NUM_CTX},
    }, timeout=_TIMEOUT_SEC)
    response.raise_for_status()
    body = response.json()
    prompt_tokens = body.get("prompt_eval_count")
    if isinstance(prompt_tokens, int) and prompt_tokens > _NUM_CTX * _CTX_ALERT_RATIO:
        raise RuntimeError(
            f"프롬프트 {prompt_tokens} 토큰이 컨텍스트 창 {_NUM_CTX} 의 "
            f"{_CTX_ALERT_RATIO:.0%} 를 넘었다 — 사실 시트가 잘린 채 답했을 수 있어 폐기한다"
        )
    return json.loads(body["message"]["content"])


# ── 출력 검증 · 독트린 표기(드롭 아님) ───────────────────────────────────────
# 추가 매수(물타기/불타기) 제안 어휘.  이 어휘가 든 strategy 항목에 **가격 숫자 + 조건어**가 없으면
# "계획 없는 언급"으로 표기한다 — 지우지는 않는다(원 독트린 = 무계획 물타기만 금지).
_ADD_TERMS = (
    "물타기", "추가 매수", "추가매수", "추가로 매수", "분할 매수", "분할매수", "비중 확대",
    "비중확대", "불타기", "추가 진입", "추가진입", "매수 추가", "저가 매수", "저가매수",
)
_PRICE_TOKEN = re.compile(r"\d{1,3}(?:,\d{3})+|\d{3,}")
_CONDITION_TOKENS = (
    "하면", "되면", "이면", "라면", "돌파", "이탈", "확인", "도달", "조건", "계획", "경우", "시 ",
)
# 손절 완화 서술(하향·확대).  방향이 반대인 "상향/올린다"는 독트린 정합이라 어휘로 분리한다.
# 어간만 나열하면 가장 흔한 종결형("낮춘다"·"넓힌다"·"내린다")을 통째로 놓친다 — 실측으로 확인한
# 구멍이라 활용형을 문자 클래스로 덮는다.  표기 전용이므로 과탐지의 비용은 노이즈 1줄이고,
# 미탐지의 비용은 불변식과 어긋나는 조언이 표시 없이 나가는 것이다(후자가 더 비싸다).
_STOP_LOOSEN = re.compile(
    r"(손절|손절가|손절선|스탑|스톱)[^.]{0,24}?"
    r"(낮[추춰춘춤]|내[리려린]|하향|아래로|넓[히혀힌힘]|늘[리려린]|확대|완화|느슨|늦[추춰춘])"
)
# 금지 어휘가 **금지를 말하는 문장**에 들어 있으면 표기 대상이 아니다 — 실측(2026-08-02 첫 실가동)
# 에서 "현재 가격에서 추가 매수는 권장하지 않음"이 무계획 물타기 제안으로 오분류돼 드롭됐다.
# 표기는 *제안*에 붙는 것이지 *하지 말라는 조언*에 붙는 것이 아니다.
_PROHIBITION_TOKENS = (
    "않", "말라", "말고", "말 것", "마라", "금지", "자제", "지양", "삼가", "불가", "없이", "안 된",
    "안된", "권장하지", "피하",
)
_PCT_IN_TEXT = re.compile(r"[-+]?\d{1,3}(?:\.\d+)?\s*%")


# 모델이 JSON null 을 못 쓰고 문장 안에 적어 넣는 흔적("… 올릴 필요 없음(null)").  실측 2026-08-02:
# 5회 실가동 중 2회에서 stop_adjustment 에 나왔다.  조언 내용이 아니라 스키마 부스러기이므로 표시 전에
# 지운다 — 조언 문장을 지우는 것과는 다른 일이다(내용 삭제 0 원칙과 무충돌).
_NULL_ARTIFACT = re.compile(r"\s*\(\s*null\s*\)", re.IGNORECASE)
_NULL_WORDS = {"null", "none", "n/a"}


def _clip(value: Any, limit: int = _MAX_FIELD) -> str | None:
    if not isinstance(value, str) or not value.strip():
        return None
    text = _NULL_ARTIFACT.sub("", value).strip()
    if text.lower() in _NULL_WORDS:
        return None  # 문자열 "null" = 모델이 값 없음을 말한 것(빈 문장으로 화면에 내보내지 않는다)
    return text[:limit] or None


def _string_list(raw: Any) -> list[str]:
    if not isinstance(raw, list):
        return []
    items = [_clip(item) for item in raw[:_MAX_ITEMS]]
    return [item for item in items if item]


def _doctrine_tension(text: str) -> str | None:
    """봇 불변식과 긴장이 있는 서술이면 그 사유(없으면 ``None``).  **항목은 지우지 않는다.**

    구 버전은 같은 판정으로 항목을 드롭했다(``house_rule_filtered``).  대표님 2026-08-02 지시로
    드롭을 폐기하고 표기만 남긴다 — 필터가 "손절 타이트하게" 같은 핵심 조언까지 삼키던 문제의
    근본 수리다.  금지를 말하는 문장("추가 매수는 하지 않는다")은 여전히 표기 대상이 아니다.
    """
    if any(token in text for token in _PROHIBITION_TOKENS):
        return None
    if _STOP_LOOSEN.search(text):
        return "손절을 낮추라는 제안 — 봇 불변식(손절은 올릴 수만 있다)과 어긋난다(수동 판단 몫)"
    if any(term in text for term in _ADD_TERMS):
        planned = bool(_PRICE_TOKEN.search(text)) and any(
            token in text for token in _CONDITION_TOKENS
        )
        if not planned:
            return "가격·조건 없는 추가매수 언급 — 충동 물타기와 계획 물타기를 가르는 것은 계획의 유무다"
    return None


def _annotate(items: Sequence[str], label: str) -> list[str]:
    """항목별 독트린 표기(``⚠ <label> N번: <사유>``).  내용은 그대로 두고 주석만 만든다."""
    notes = []
    for index, item in enumerate(items, start=1):
        tension = _doctrine_tension(item)
        if tension is not None:
            notes.append(f"⚠ {label} {index}번: {tension}")
    return notes


def _averaging_down(raw: Any) -> tuple[dict[str, Any] | None, str | None, list[str]]:
    """``averaging_down`` 판단 파싱 → ``(payload, 결손 사유, 독트린 표기)``.

    stance 는 **필수**다 — "지금 물을 탈 자리인가"를 매번 명시 판단하게 하는 것이 이 필드의 존재
    이유이고, 없거나 enum 밖이면 결손 사유를 돌려 재요구(strict)한다.  YES 계열인데 가격이 없는
    계획은 충동 물타기라 같은 취급이다.  재시도에서도 채워지지 않으면 payload 는 있는 그대로 두고
    ``schema_shortfall``·``doctrine_notes`` 로 드러낸다(빈 판단을 정상으로 위장하지 않는다).
    """
    if not isinstance(raw, Mapping):
        return None, "averaging_down 판단 없음(물 탈 자리인지 명시하지 않았다)", []
    stance_raw = raw.get("stance")
    stance = (
        stance_raw.strip().upper().replace(" ", "_") if isinstance(stance_raw, str) else None
    )
    reasoning = _clip(raw.get("reasoning"))
    plan = _clip(raw.get("plan"))
    if stance not in _AVERAGING_STANCES:
        # stance 는 못 쓰지만 근거·계획 문장은 살린다(내용 삭제 0) — 미달 사실만 따로 적는다.
        salvaged = (
            {"stance": None, "reasoning": reasoning, "plan": plan}
            if (reasoning or plan) else None
        )
        return salvaged, f"averaging_down.stance 가 enum 밖이다: {stance_raw!r}"[:120], []
    if reasoning is None:
        return (
            {"stance": stance, "reasoning": None, "plan": plan},
            f"averaging_down.reasoning 이 비었다(stance={stance} 의 근거 없음)",
            [],
        )
    payload = {"stance": stance, "reasoning": reasoning, "plan": plan}
    notes: list[str] = []
    if stance in _PLANNED_STANCES and (plan is None or not _PRICE_TOKEN.search(plan)):
        return payload, (
            f"averaging_down.plan 에 매수 가격이 없다(stance={stance} — 계획 없는 물타기)"
        ), [f"⚠ 물타기 판단({stance}): 가격·수량 계획이 비었다 — 계획 없는 물타기는 충동 물타기다"]
    if plan is not None:
        tension = _doctrine_tension(plan)
        if tension is not None:
            notes.append(f"⚠ 물타기 계획: {tension}")
        if "%" not in plan and re.search(r"\d+\s*주", plan) is None:
            notes.append("⚠ 물타기 계획에 수량(비율·주수)이 없다 — 가격만으로는 계획이 완성되지 않는다")
    return payload, None, notes


def _math_mismatches(texts: Sequence[str], checked: Sequence[Decimal]) -> list[str]:
    """LLM 이 인용한 % 중 우리가 준 값과 ±0.5%p 안에서 맞지 않는 것.

    항목을 지우지 않는다 — 지우면 "그럴듯하지만 틀린 숫자"가 조용히 사라져 무엇이 어긋났는지
    아무도 모른다.  드러내고 화면이 표시하게 한다(§3-O 조용한 폴백 금지).
    """
    if not checked:
        return []
    found: list[str] = []
    for text in texts:
        for token in _PCT_IN_TEXT.findall(text):
            value = _dec(token.replace("%", "").strip())
            if value is None:
                continue
            if all(
                min(abs(value - known), abs(abs(value) - abs(known))) > _PCT_TOLERANCE
                for known in checked
            ):
                found.append(token.strip())
    return list(dict.fromkeys(found))


def _hygiene_filter(items: list[str], label: str, dropped: list[str]) -> list[str]:
    """목록에서 오염 항목만 빼고 사유를 ``dropped`` 에 적는다(조용한 축소 금지)."""
    kept: list[str] = []
    for item in items:
        reason = injection_reason(item)
        if reason is None:
            kept.append(item)
        else:
            dropped.append(f"{label} 1건 폐기 — {reason}")
    return kept


def validate_advice(
    raw: Any, sheet: PositionFactSheet, *, strict: bool = True
) -> dict[str, Any] | None:
    """스키마·enum 검증 + 독트린 표기 + 수치 대조.  필수 필드 결손 = ``None``(전체 폐기).

    **하우스 불변식으로는 한 항목도 버리지 않는다**(대표님 2026-08-02 지시).  봇 불변식과 긴장이
    있는 항목은 원문 그대로 실리고 ``doctrine_notes`` 에 "⚠ …" 표기만 붙는다.  구
    ``house_rule_filtered`` 는 폐기했고 하위호환을 위해 빈 배열만 남긴다.

    ⚠️ **단 오염은 예외다**(2026-08-05 교차검수 S1).  스키마를 통과했다는 것은 형식이 맞다는 뜻이지
    믿을 수 있다는 뜻이 아니다 — 지식 주입 이후 조언 프롬프트에는 외부 문서 파생 자료가 들어가므로,
    산출 문자열이 그 자료의 지시·비밀·한자를 물고 나올 수 있다.  그런 필드는 **폐기**하고 그 사실을
    ``hygiene_dropped`` 와 ``doctrine_notes`` 에 남긴다(내용 판단이 아니라 오염 판단이며, 조언의
    허용 어휘·권한은 그대로다).

    ``strict`` = 프롬프트가 명시한 **항목 수 하한**(position_math·strategy 3개)과 ``averaging_down``
    판단(stance·근거·YES 계열의 가격 계획)까지 요구할지.  첫 시도는 strict 로 받고, 재시도에서도
    모자라면 ``schema_shortfall`` 에 그 사실을 적은 채로 채택한다 — 얇은 조언을 감추는 것보다
    "얇다는 사실과 함께 보여주는" 편이 정직하다(§3-O).
    """
    if not isinstance(raw, dict):
        return None
    verdict = raw.get("verdict")
    verdict = verdict.strip().upper() if isinstance(verdict, str) else None
    if verdict not in _VERDICTS:
        return None
    conviction = raw.get("conviction")
    if isinstance(conviction, str) and conviction.strip().isdigit():
        conviction = int(conviction.strip())
    if isinstance(conviction, float) and float(conviction).is_integer():
        conviction = int(conviction)
    if isinstance(conviction, bool) or not isinstance(conviction, int) or not 1 <= conviction <= 5:
        return None
    headline = _clip(raw.get("headline"))
    invalidation = _clip(raw.get("invalidation"))
    strategy = _string_list(raw.get("strategy"))
    position_math = _string_list(raw.get("position_math"))
    if headline is None or not strategy or not position_math:
        return None
    averaging, averaging_gap, notes = _averaging_down(raw.get("averaging_down"))
    stop_adjustment = _clip(raw.get("stop_adjustment"))
    shortfall = [
        f"{name} {minimum}개 이상 요구 — {len(items)}개"
        for name, items, minimum in (
            ("position_math", position_math, _MIN_POSITION_MATH),
            ("strategy", strategy, _MIN_STRATEGY),
        )
        if len(items) < minimum
    ]
    if averaging_gap is not None:
        shortfall.append(averaging_gap)
    if shortfall and strict:
        return None  # 한 번 더 요구한다(재시도에서도 모자라면 사실과 함께 채택)

    # ── 오염 검사(스키마 통과 ≠ 신뢰 통과) ──
    # headline 은 조언의 얼굴이라 오염이면 조언 전체를 폐기하고, 목록·선택 필드는 그 항목만 버린다.
    hygiene_dropped: list[str] = []
    head_reason = injection_reason(headline)
    if head_reason is not None:
        logger.warning("position_advice: headline 오염 폐기 — %s", head_reason)
        return None
    clean_strategy: list[str] = []
    for item in strategy:
        reason = injection_reason(item)
        if reason is None:
            clean_strategy.append(item)
        else:
            hygiene_dropped.append(f"대응 전략 1건 폐기 — {reason}")
    if not clean_strategy:
        return None  # 전략이 통째로 오염이면 남길 조언이 없다
    strategy = clean_strategy
    if stop_adjustment is not None:
        stop_reason = injection_reason(stop_adjustment)
        if stop_reason is not None:
            hygiene_dropped.append(f"손절 조정 제안 폐기 — {stop_reason}")
            stop_adjustment = None
    clean_risks = _hygiene_filter(_string_list(raw.get("risks")), "리스크", hygiene_dropped)
    clean_checkpoints = _hygiene_filter(
        _string_list(raw.get("checkpoints")), "체크포인트", hygiene_dropped,
    )
    if invalidation is not None and injection_reason(invalidation) is not None:
        hygiene_dropped.append("무효화 조건 폐기 — 외부 자료 오염 흔적")
        invalidation = None

    notes.extend(_annotate(strategy, "대응 전략"))
    if stop_adjustment is not None:
        tension = _doctrine_tension(stop_adjustment)
        if tension is not None:
            notes.append(f"⚠ 손절 조정 제안: {tension}")
    notes.extend(f"⚠ {item}" for item in hygiene_dropped)
    return {
        "verdict": verdict,
        "conviction": conviction,
        "headline": headline,
        "position_math": position_math,
        "averaging_down": averaging,
        "stop_adjustment": stop_adjustment,
        "strategy": strategy,
        "risks": clean_risks,
        "invalidation": invalidation,
        "checkpoints": clean_checkpoints,
        "doctrine_notes": notes,
        # 폐기된 드롭 필터의 자리 — 빈 배열로만 남긴다(옛 캐시·소비자 하위호환. 내용은 이제
        # 지우지 않으므로 여기에 채워질 항목은 없다).
        "house_rule_filtered": [],
        "math_mismatch": _math_mismatches([headline, *position_math], sheet.checked_pcts),
        "schema_shortfall": shortfall,
        # 오염으로 버린 항목의 사유(빈 배열 = 오염 0). 조언이 조용히 얇아지지 않게 한다.
        "hygiene_dropped": hygiene_dropped,
        "execution_authority": "ADVISORY_ONLY",
    }


# ── 지문·캐시 ───────────────────────────────────────────────────────────────
def _price_key(price: Decimal | None, market: str) -> str:
    """지문용 현재가 — KR 은 원 단위 정수, 그 외는 소수 2자리로 반올림(틱 잡음으로 재호출 방지)."""
    if price is None:
        return "none"
    step = Decimal("1") if market.upper() == "KR" else Decimal("0.01")
    return str(price.quantize(step, rounding=ROUND_HALF_UP))


def advice_fingerprint(
    position: ManualPosition,
    review: ManualPositionReview,
    *,
    analysis: Mapping[str, Any] | None,
    scenarios: Sequence[Mapping[str, Any]],
    model: str,
    knowledge_key: str = "none",
) -> str:
    """같은 입력이면 같은 지문 = LLM 재호출 0.  여기 없는 입력은 바뀌어도 조언이 갱신되지 않는다.

    ``knowledge_key`` = 주입된 지식의 지문(KN-2).  지식을 프롬프트에 넣고 지문에서 빠뜨리면 새 리포트를
    등록해도 조언이 옛것으로 얼어붙는다(형제 지문 함수들이 같은 결함으로 이미 한 번씩 수리됐다)."""
    # ``analysis_id`` 가 먼저다: 실측(2026-08-02) 저장본에서 ``revision`` 은 종목·회차와 무관한
    # generator 상수("company_analysis:stock_analyze_once.v1")라 그것을 지문에 쓰면 [분석]을 다시
    # 돌려도 조언이 옛것으로 얼어붙는다.  ``analysis_id`` 는 내용에서 파생된 식별자라 내용이
    # 바뀌면 바뀌고, 같은 내용이면 그대로다(= 재호출 0 이 옳은 경우).
    analysis_revision = (
        str(analysis.get("analysis_id") or analysis.get("revision") or "none")
        if isinstance(analysis, Mapping) else "none"
    )
    scenario_key = "|".join(
        f"{row.get('scenario_id')}:{row.get('state')}:{row.get('stop')}:{row.get('target')}"
        for row in scenarios if isinstance(row, Mapping)
    )
    scenario_hash = hashlib.sha1(scenario_key.encode("utf-8")).hexdigest()[:12]
    return "|".join((
        PROMPT_REVISION, model, position.symbol, str(position.avg_entry), str(position.quantity),
        analysis_revision, scenario_hash, _price_key(review.current_price, position.market),
        knowledge_key,
    ))


def resolve_model(model: str | None = None) -> str:
    """조언 모델 = 인자 > ``POSITION_ADVISOR_MODEL`` > ``INTERPRETATION_MODEL`` > 기본(14b)."""
    return (
        model
        or os.environ.get("POSITION_ADVISOR_MODEL", "").strip()
        or os.environ.get("INTERPRETATION_MODEL", "").strip()
        or _DEFAULT_MODEL
    )


def generate_position_advice(
    position: ManualPosition,
    review: ManualPositionReview,
    *,
    analysis: Mapping[str, Any] | None = None,
    scenarios: Sequence[Mapping[str, Any]] = (),
    state_dir: str | Path | None = None,
    knowledge_root: str | Path | None = None,
    model: str | None = None,
    force: bool = False,
    generate_fn=None,
) -> tuple[dict[str, Any], bool]:
    """보유 1건 조언 생성/재사용.  반환 = (조언 payload, 캐시 적중 여부).

    캐시는 입력 지문 단위다(:func:`advice_fingerprint`) — 같은 평단·수량·분석 revision·시나리오
    좌표·현재가·주입 지식이라면 모델을 다시 부르지 않는다.  ``force=True`` 는 지문이 같아도 재생성한다.

    KN-2: 이 종목·섹터의 축적 지식 상위 :data:`DEFAULT_TOP_N` 건을 **사실 시트의 자료 블록**으로
    붙인다(0건이면 블록 자체가 없다).  주입은 프롬프트까지이며 조언의 허용 어휘·검증
    (:func:`validate_advice`)·권한은 그대로다 — 지식이 늘어도 advisor 는 여전히 주문을 내지 못한다.

    실패는 **정직하게 올라간다**: 모델 미가동·타임아웃·두 번 연속 스키마 불일치는
    :class:`PositionAdviceUnavailable` 이고, 빈 조언이나 이전 조언을 새 것처럼 돌려주지 않는다.
    """
    resolved_model = resolve_model(model)
    identity = _section(analysis, "identity") or {}
    knowledge = search_knowledge(
        knowledge_root,
        symbol=position.symbol,
        sector=str(identity.get("sector") or "") or None,
        limit=DEFAULT_TOP_N,
        char_budget=DEFAULT_CHAR_BUDGET,
    )
    fingerprint = advice_fingerprint(
        position, review, analysis=analysis, scenarios=scenarios, model=resolved_model,
        knowledge_key=knowledge_fingerprint(knowledge),
    )
    path = position_advice_path(state_dir, position.symbol)
    if not force:
        try:
            cached = read_json_or_none(path)
        except (OSError, ValueError):
            cached = None  # 손상된 캐시는 재생성으로 덮는다(조언은 재현 가능한 파생물)
        if isinstance(cached, dict) and cached.get("source_fingerprint") == fingerprint:
            return cached, True

    sheet = build_position_fact_sheet(
        position, review, analysis=analysis, scenarios=scenarios
    )
    # 자료 블록은 사실 시트 **사본**에만 붙인다(시트 자체는 순수 산출물로 남는다).
    sheet_facts = attach_knowledge(sheet.facts, knowledge)
    generate = generate_fn if generate_fn is not None else _default_generate
    started = time.monotonic()
    advice: dict[str, Any] | None = None
    lenient: dict[str, Any] | None = None  # 하한만 미달이던 1회차 답(재시도가 죽으면 이것을 쓴다)
    notes: list[str] = []
    for attempt in (1, 2):  # 구조화 출력은 1회 재시도까지 — 그 뒤엔 정직 실패
        try:
            raw = generate(resolved_model, sheet_facts)
        except Exception as exc:  # 전송·파싱 실패 전부를 사유와 함께 올린다(삼키지 않는다)
            notes.append(f"{attempt}회차 호출 실패: {type(exc).__name__}: {exc}"[:300])
            continue
        advice = validate_advice(raw, sheet, strict=attempt == 1)
        if advice is not None:
            break
        if attempt == 1:
            lenient = validate_advice(raw, sheet, strict=False)
        notes.append(f"{attempt}회차 출력이 스키마(verdict·확신·물타기 판단)를 만족하지 못했다")
    if advice is None and lenient is not None:
        advice = lenient  # 쓸 수 있는 답을 재시도 실패로 버리지 않는다(미달 사실은 payload 에 남는다)
        notes.append("재시도가 실패해 1회차의 항목 수 미달 답을 그대로 채택했다")
    if advice is None:
        raise PositionAdviceUnavailable(
            f"로컬 LLM({resolved_model}) 조언 생성 실패 — " + " / ".join(notes)
        )

    advice.update({
        "generation_notes": notes,
        "symbol": position.symbol,
        "market": position.market,
        "model": resolved_model,
        "generated_at_utc": utc_now_iso(),
        "source_fingerprint": fingerprint,
        "elapsed_sec": round(time.monotonic() - started, 2),
        "fact_sheet": sheet.facts,
    })
    write_json(path, advice)
    logger.info(
        "position_advice: 생성(symbol=%s verdict=%s 물타기=%s notes=%d mismatch=%d elapsed=%.1fs)",
        position.symbol, advice["verdict"],
        (advice["averaging_down"] or {}).get("stance", "UNSTATED"),
        len(advice["doctrine_notes"]), len(advice["math_mismatch"]), advice["elapsed_sec"],
    )
    return advice, False


__all__ = [
    "PROMPT_REVISION",
    "SYSTEM_PROMPT",
    "PositionAdviceUnavailable",
    "PositionFactSheet",
    "advice_fingerprint",
    "build_position_fact_sheet",
    "consensus_facts",
    "generate_position_advice",
    "resolve_model",
    "validate_advice",
]
