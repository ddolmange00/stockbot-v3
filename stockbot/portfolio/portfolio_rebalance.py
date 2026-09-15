"""KP-3c — 리밸런스 **제안** 생성 (주문 아님 · 순수 계산 · I/O 0).

## 무엇을 하나

:func:`trade.shared.contracts.portfolio_ledger.compute_drift` 가 낸 드리프트 행을 받아 "무엇을 얼마나
사고 줄일 것인가"의 **제안**을 만든다. 설계 입력 = ``flow_V2/strategy/plan.md`` §KP 운용 루프
③(집중·승자 트림) · ④(재평가 시계) · ⑤(리밸런스·회전율) · ⑥(매도·추가매수 기계 전용).

## 매수와 감축은 **대칭이 아니다** (이 모듈의 중심 설계)

  · **매수(적립) = 목표까지** — §KP ⑥ "추가매수(모아가기) = 현금 도착 즉시 투입 ·
    ``(목표비중-현재비중)×자본`` · 평단 함수 금지". 밴드 경계에서 멈추지 않는다.
  · **감축 = 승자 트림 전용** — §KP ③ "평가익 성장분은 **15% 초과 시만 10%로 트림**(승자 강제매도
    금지)". 밴드를 넘긴 오버웨이트라고 팔지 않는다(그건 승자를 자르는 행위다). 밴드 초과분은
    ``over_band_unproposed`` 로 열거만 한다.
  · 이 비대칭은 비용 구조로도 정당하다 — KR 편도 비용 실측(``trade/shared/quant/cost_model.py``
    ``DEFAULT_KR_COST``): 매수 0.065%(수수료 0.015 + 슬리피지 5bp) vs **매도 0.265%**(+ 증권거래세
    0.20%). 파는 쪽이 4배 비싸므로 같은 규칙을 양쪽에 대칭 적용하면 비용이 비대칭으로 샌다.

## 경계 (이 모듈이 하지 **않는** 것)

주문을 만들지 않는다 · 체결하지 않는다 · 파일을 읽거나 쓰지 않는다. 여기 있는 것은 순수 함수와 그
산출 계약뿐이고 상위 레이어(infra·execute·surface)를 import 하지 않는다.

소비자(KP-3d, 2026-08-04 배선): ``trade/infra/runtime/core_rebalance.py`` 가 이 모듈의
:func:`build_rebalance_plan` 과 :func:`exposure_governor` 를 호출해 **actionable 제안만** core 전용
체결 원장(``trade/shared/contracts/core_book.py``)에 반사실 체결로 기록한다. 실주문은 여전히 0 이다.

## 매도 입력 하드 차단 (§KP ⑥ — 시그니처가 최종 집행)

원장(``portfolio_ledger.FORBIDDEN_REMOVE_INPUTS``)이 막는 것은 매도 **사유 라벨**이고, 값 자체를 계산에
쓰는 것은 막지 못한다. 그 최종 집행이 **이 모듈의 시그니처**다: :func:`build_rebalance_plan` 은 평단
(avg entry)·수익률 순위(pnl rank)·미실현 손익을 **인자로 받지 않는다**. 받지 않으므로 쓸 수 없다.
근거 = 기관 트레이더도 매도 결정에서 연 -80bp 를 잃고(Akepanidtaworn, Journal of Finance 2023 [C])
원인이 포폴 내 수익률 순위·평단 대비 같은 현저성 휴리스틱(Ben-David & Hirshleifer V자 [C])이다.
감축 사유는 항상 기계 문자열 :data:`REASON_WINNER_TRIM` 하나이며 재량 어휘가 없다.
이 성질은 ``tests/unit/test_portfolio_rebalance.py`` 의 시그니처 lock 테스트가 잠근다.

## 밴드는 소비만 한다 (이원화 금지)

밴드(5/25 파라미터)는 :class:`~trade.shared.contracts.portfolio_ledger.DriftRow` 의 ``band_pp`` 를
**그대로 소비**한다 — 여기서 다시 계산하면 같은 규칙이 두 곳에 살고, 한쪽만 바뀌는 순간 화면의
"상태"와 제안의 판정이 조용히 어긋난다. 이 모듈에서 밴드가 하는 일은 **"거래할 만큼 벌어졌나"의
문턱**이지 목적지가 아니다(목적지는 매수=목표 · 감축=트림 상한).

⚠️ 인용 정직성: 비례 거래비용 아래에서 최적 정책이 "무거래 구간 + 경계로의 최소 이동" 형태라는
이론 계열이 있다고 알려져 있으나 **이 저장소에서 1차 출처를 확인하지 않았다([U])**. 밴드가 아끼는
비용은 "밴드 안에서 거래하지 않는 것"에서 나오고, 목적지를 경계로 잡느냐 목표로 잡느냐는 건당
규모와 재발화 빈도의 교환일 뿐이다 — 그래서 목적지는 이론이 아니라 §KP ③⑥ 설계가 정한다.

## 한계 (정직 표기 — 숨기지 않는다)

  · 월말 회피·거래일 판정은 **주말만 제외한 단순 달력**이다. KR 휴장일(공휴일·임시휴장)을 반영하지
    않으므로 실제 거래일과 어긋날 수 있다(:data:`MONTH_END_CALENDAR_NOTE` 로 plan 에 각인).
  · 회전율 캡의 분자(이번 달 이미 판 비중)는 **caller 주입**이고, 미상(None)이면 감축 제안을
    **전부 억제**한다(fail-closed — 하드 캡을 "판정 못 했으니 통과"로 쓸 수 없다).
  · :func:`monthly_turnover_from_closed_trades` 는 ``ClosedTrade`` 형태의 원장을 받는 함수다.
    shadow 단타 book 의 회전율을 core 캡 분자로 넣지 말 것(다른 book 을 판정하게 된다).
    ⚠️ **core 원장의 회전율은 이 함수가 아니라** ``core_book.monthly_traded_notional_krw`` 가 낸다 —
    core 체결은 ``ClosedTrade`` 가 아니라 ``CoreFill`` 이고(진입/청산 쌍이 아니라 단일 다리),
    그래서 side 를 항등식으로 역산할 필요가 없다. 이 함수는 satellite 원장 축의 관측용으로 남는다.
  · 변동성 급등 임시 트리거(MSCI 식)·모멘텀 **재구성 분기** 축은 이 모듈에 **없다**(§KP ④에는 있다).
    각각 실현변동성 시계열·재구성 파이프라인 배선이 필요하다. 보유 종목 실적발표일 강제 재평가의
    **데이터 전제**(실적 캘린더가 보유·목표 종목을 대상에 포함)는 KP-3d 에서 배선했고, 그 캘린더를
    재평가 트리거로 소비하는 부분은 아직 없다.
  · §KP ⑤의 **12분할 시간축 트랜치**와 **보유 밴딩**(진입 rank ≤ N · 유지 rank ≤ 2N)도 여기 없다.
    앞은 집행 스케줄이라 KP-3d(``trade/infra/runtime/core_rebalance.py``)가 소유하고, 뒤는 목표
    편입·제거 규칙이라 KP-3b 소유다.
"""
from __future__ import annotations

import math
import re
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from datetime import date, timedelta
from typing import Any

from stockbot.learning.exit_attribution.closed_trade_builder import (
    ClosedTradeBuildResult,
    ClosedTradeDiagnostic,
)
from stockbot.markets.kr.calendar.market_session import TradingDayCalendar
from stockbot.markets.kr.cost_model import DEFAULT_KR_COST
from stockbot.shared.contracts.portfolio_ledger import (
    DRIFT_NOT_HELD,
    DRIFT_UNTARGETED,
    FORBIDDEN_REMOVE_INPUTS,
    SINGLE_NAME_ENTRY_CAP_FRAC,
    DriftRow,
)
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeStatus


class RebalanceError(ValueError):
    """리밸런스 제안 계약 위반. 무효 입력을 None·0 으로 강등하지 않고 항상 fail-loud."""


# ── 제안 행동·사유 어휘 ────────────────────────────────────────────────────────────────
ACTION_BUY = "BUY"
ACTION_TRIM = "TRIM"

# 사유는 **기계 문자열만**이다. "비싸 보여서"·"수익 실현" 같은 재량 어휘를 넣는 순간 §KP ⑥ 이 막으려는
# 현저성 휴리스틱이 사유 칸으로 다시 들어온다.
REASON_ACCUMULATE_UNDERWEIGHT = "underweight_accumulate_to_target"   # §⑥ 적립: 목표까지
REASON_ACCUMULATE_NOT_HELD = "not_held_accumulate_to_target"         # 목표는 있는데 보유 0
REASON_WINNER_TRIM = "winner_weight_above_trim_trigger"              # §③ 15% 초과 → 10%
PROPOSAL_REASONS = frozenset({
    REASON_ACCUMULATE_UNDERWEIGHT, REASON_ACCUMULATE_NOT_HELD, REASON_WINNER_TRIM,
})
if PROPOSAL_REASONS & FORBIDDEN_REMOVE_INPUTS:
    raise RuntimeError(
        "제안 사유 어휘가 매도 하드 차단 입력과 겹친다 — 차단이 무력화된다: "
        f"{sorted(PROPOSAL_REASONS & FORBIDDEN_REMOVE_INPUTS)}"
    )

# ── 억제(suppress) 사유 ────────────────────────────────────────────────────────────────
# 억제는 **삭제가 아니다**: 제안은 그대로 남기고 왜 지금 집행하지 않는지를 붙인다(숨기면 다음 세션이
# "왜 안 샀지"를 다시 조사한다).
SUPPRESS_CASH_EXHAUSTED = "cash_exhausted"
SUPPRESS_TURNOVER_CAP = "turnover_cap_exceeded"
SUPPRESS_TURNOVER_UNKNOWN = "turnover_unknown"          # 분자 미상 → fail-closed(감축 측)
SUPPRESS_BELOW_COST_THRESHOLD = "below_cost_threshold"
SUPPRESS_INCONSISTENT_ROW = "inconsistent_row"          # 그 행만 격리(plan 전체 예외 금지)
SUPPRESS_MONTH_END = "month_end_window"
SUPPRESS_NON_TRADING_DATE = "non_trading_date"
SUPPRESS_REASONS = frozenset({
    SUPPRESS_CASH_EXHAUSTED, SUPPRESS_TURNOVER_CAP, SUPPRESS_TURNOVER_UNKNOWN,
    SUPPRESS_BELOW_COST_THRESHOLD, SUPPRESS_INCONSISTENT_ROW, SUPPRESS_MONTH_END,
    SUPPRESS_NON_TRADING_DATE,
})
SUPPRESS_REASON_TEXT: dict[str, str] = {
    SUPPRESS_CASH_EXHAUSTED: "현금 소진 — 다음 현금 도착 대기",
    SUPPRESS_TURNOVER_CAP: "회전율 캡 — 이번 달 매도 한도 소진",
    SUPPRESS_TURNOVER_UNKNOWN: "회전율 판정 불가 — 이번 달 매도 비중 미상(하드 캡이라 보류)",
    SUPPRESS_BELOW_COST_THRESHOLD: "금액이 최소 문턱 미만 — 비용 대비 무의미한 소액 발화",
    SUPPRESS_INCONSISTENT_ROW: "드리프트 행이 자기모순 — 이 행만 격리",
    SUPPRESS_MONTH_END: "월말/분기말 회피 창",
    SUPPRESS_NON_TRADING_DATE: "거래일이 아니다(주말)",
}

# ── 승자 트림 (§KP ③) ─────────────────────────────────────────────────────────────────
# "단일종목 진입 8~10% 캡 · 평가익 성장분은 15% 초과 시만 10%로 트림(승자 강제매도 금지)".
# 트림 목적지는 원장의 단일종목 진입 캡과 **같은 값**이라 상수를 복사하지 않고 그것을 재사용한다
# (§③ 한 문장이 두 상한을 같은 수로 말한다 — 값 이원화 금지).
# 이 규칙은 원장 계약의 전제이기도 하다: ``portfolio_ledger.PortfolioLedgerEvent`` 의
# REBALANCE_RECORD 가 보유 비중 cap 을 1.0 으로 두는 사유 주석이 "평가익으로 15% 까지 자란 승자의
# 상태를 기록할 수 있어야 하고(승자 강제매도 금지)"다.
# ⚠️ 15%·10% 는 설계 확정값이지만 측정 대상이다(caller-override).
WINNER_TRIM_TRIGGER_FRAC = 0.15
WINNER_TRIM_TARGET_FRAC = SINGLE_NAME_ENTRY_CAP_FRAC        # = 0.10
OVER_BAND_UNPROPOSED_NOTE = (
    "밴드를 넘긴 오버웨이트지만 §KP ③ 승자 보유 규칙(15% 초과 시만 10%로 트림)에 걸리지 않아 감축을 "
    "제안하지 않는다 — 승자 강제매도 금지."
)

# ── 회전율 캡 (§KP ⑤ — core 월 3% 편측 · **매도 측만**) ────────────────────────────────
# "편측"(one-sided) = 매수 합과 매도 합을 각각 본다(왕복 합산이 아니다). 그리고 §⑤ 는 신규 현금
# 매수를 **"회전율 0 리밸런싱"** 이라 부른다 — 새 돈을 넣어 비중을 맞추는 것은 포트폴리오를 회전시킨
# 것이 아니다(표준 회전율도 min(매수, 매도)/AUM 로 재며 신규 자금 투입분은 분자에서 빠진다).
# 그래서 이 모듈의 캡은 **감축(TRIM)에만** 걸린다. 이 모듈의 BUY 는 전부 현금 지불이다(매도 대금으로
# 매수를 만드는 경로가 없다) — 그런 경로가 생기면 그때는 캡 분자에 들어가야 한다.
# ⚠️ **전제의 정직화**(적대검수): "신규 현금"과 "매도 대금"을 이 시스템은 **구분하지 못한다** —
# 외부 입금 원장이 없어 현금은 하나의 풀이고, 트림 대금이 그 풀에 섞여 다음 날 매수로 나갈 수 있다.
# 표준 회전율 정의(신규 자금 제외)를 그대로 적용할 근거가 그만큼 약하다는 뜻이다. 그럼에도 매수를
# 캡에서 빼는 것이 안전한 이유는 **매도측 3% 캡이 이미 상한**이기 때문이다: 재투입될 수 있는 대금의
# 총량이 월 3% 로 묶여 있으므로, 매수를 면제해도 회전율(min(매수,매도)/AUM)이 그 위로 갈 수 없다.
# 외부 입금 원장이 생기면 이 근사는 실측으로 대체한다.
# 측정 후 조정 대상이다(§KP 하드코딩 금지 목록의 정신 — 관행·추정값은 상수 직결 대신 override 가능).
# ⚠️ 인용 정직성: plan §KP ⑤ 는 이 3% 에 [C](1차·2출처) 표시를 붙이지 않았다. 회전율을 묶는다는
# **방향**은 설계 확정이지만 폭 3% 는 1차 출처가 확인된 값이 아니므로 [C] 로 인용하지 않는다.
CORE_MONTHLY_TURNOVER_CAP_FRAC = 0.03

TURNOVER_CAP_OK = "OK"
TURNOVER_CAP_CAPPED = "CAPPED"
TURNOVER_CAP_UNKNOWN = "UNKNOWN"   # 분자 미상 = 판정 불가 → 감축 fail-closed(통과 아님)

# ── 최소 제안 금액 (소액 재발화 차단) ──────────────────────────────────────────────────
# KR 편도 비용 실측 = ``DEFAULT_KR_COST``(수수료 0.015% 양측 · 증권거래세 0.20% 매도만 · 슬리피지
# 5bp/편도) → 매수 0.065% · 매도 0.265% 로 파는 쪽이 4배 비싸다.
# ⚠️ **이 문턱은 비용 모델에서 유도되지 않는다**: 비용이 금액에 비례하므로 비례 비용만으로는 최소
# 금액이 나오지 않는다(작게 사면 비용도 작다). 이 문턱이 실제로 막는 것은 ①1주 미만·호가 단위로
# 집행 자체가 불가능한 금액 ②경계 근처에서 매일 재발화하는 먼지 제안의 운영 마찰이다. 따라서 값은
# **관행값**이고 caller-override 다. 비용 감각만 위 모델에 고정한다 — 10만원 제안의 편도 비용은
# 매수 65원 · 매도 265원이다.
MIN_PROPOSAL_NOTIONAL_KRW = 100_000.0
ONE_WAY_BUY_COST_PCT = DEFAULT_KR_COST.commission_rate_pct + DEFAULT_KR_COST.slippage_pct()
ONE_WAY_SELL_COST_PCT = (
    DEFAULT_KR_COST.commission_rate_pct
    + DEFAULT_KR_COST.tax_rate_pct
    + DEFAULT_KR_COST.slippage_pct()
)

# ── 월말/분기말 회피 (§KP ⑤) ───────────────────────────────────────────────────────────
# ⚠️ N=3 은 **1차 출처가 없는 관행값**이다(§KP ⑤ 는 "월말/분기말 회피"라고만 한다). 인덱스 리밸런싱·
# 윈도드레싱이 몰리는 구간을 피한다는 방향만 근거가 있고 폭은 측정 대상이라 caller-override 로 둔다.
# 분기말은 월말의 부분집합이라 별도 창을 두지 않는다(3·6·9·12월 말이 자동 포함).
DEFAULT_MONTH_END_AVOID_TRADING_DAYS = 3
MONTH_END_CALENDAR_NOTE = (
    "월말 회피 창·거래일 판정은 주말만 제외한 단순 달력 기준이다 — KR 휴장일(공휴일·임시휴장) "
    "미반영이라 실제 거래일과 어긋날 수 있다."
)
# 업그레이드 경로(KP-3d 배선 지점 소유): 저장소에 이미 XKRX 로컬 캘린더가 있다(exchange-calendars ·
# ``stockbot/app/runtime/idle_policy.py:246`` 어댑터 · 런타임 KRX 호출 0). 이 모듈은 순수 함수 계약이라
# 무거운 캘린더를 끌어들이지 않지만, 배선 지점에서 실제 거래일 창을 주입하면 위 근사가 사라진다.
# (``stockbot/shared/kis/holiday_calendar.py`` 의 1차 캘린더는 KIS API 클라이언트가 필요해 여기서는 불가.)

# ── 재평가 시계 (§KP ④ — 신호군별. 전역 시계 금지) ─────────────────────────────────────
# [C] 인 것 = §KP ④의 자기상관 값(모멘텀 0.05 · 퀄리티 0.72 · 밸류 0.70+, Baker 외)과 거기서 나오는
# **순서**(모멘텀을 가장 자주, 밸류를 가장 드물게). 자기상관이 낮은 신호일수록 자주 다시 봐야 하고,
# 높은 신호를 자주 보면 잡음에 반응해 회전율만 태운다.
# ⚠️ 반면 **30/182/365 라는 숫자 자체는 [C] 가 아니다** — §KP ④의 "월간/반기/연간"을 옮긴 관행
# 근사이고, 거래일이 아니라 **달력일**이며 달·반기·연의 실제 길이도 아니다(고정 일수).
REVIEW_MOMENTUM = "momentum"
REVIEW_QUALITY = "quality"
REVIEW_VALUE = "value"
REVIEW_HORIZON_DAYS: dict[str, int] = {
    REVIEW_MOMENTUM: 30,    # 월간 ⚠️ 달력일 관행 근사
    REVIEW_QUALITY: 182,    # 반기 ⚠️ 달력일 관행 근사
    REVIEW_VALUE: 365,      # 연간 ⚠️ 달력일 관행 근사
}
REVIEW_NEVER = "never_reviewed"
REVIEW_ELAPSED = "horizon_elapsed"
REVIEW_WITHIN = "within_horizon"
REVIEW_FUTURE = "last_reviewed_in_future"

# 비교 허용오차. 비중은 사람이 0.03 같은 십진수로 적는데 float 합은 0.030000000000000002 이 되기도
# 한다(1e-9 = 자본 2천만원 기준 0.02원 — 잡음으로 캡을 걸지 않되 의미 있는 초과는 그대로 잡는다).
_FRAC_EPSILON = 1e-9
_KRW_EPSILON = 1e-6

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_MONTH_RE = re.compile(r"^\d{4}-\d{2}$")


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. 검증기 (전부 fail-loud)
# ══════════════════════════════════════════════════════════════════════════════════════
# portfolio_ledger 에 같은 성격의 검증기가 있지만 그쪽은 private(_number 등)이라 가져다 쓰지 않는다 —
# 다른 모듈의 밑줄 이름에 의존하면 그 모듈의 내부 정리가 이쪽을 조용히 깨뜨린다. 대신 여기서 필요한
# 최소형만 둔다(사유 문자열은 이 모듈의 계약을 말한다).

def _number(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise RebalanceError(f"{name} must be a number, got {value!r}")
    out = float(value)
    if not math.isfinite(out):
        raise RebalanceError(f"{name} must be finite, got {value!r}")
    return out


def _positive(value: object, name: str) -> float:
    out = _number(value, name)
    if out <= 0.0:
        raise RebalanceError(f"{name} must be > 0, got {value!r}")
    return out


def _non_negative(value: object, name: str) -> float:
    out = _number(value, name)
    if out < 0.0:
        raise RebalanceError(f"{name} must be >= 0, got {value!r}")
    return out


def _calendar_date(value: object, name: str) -> date:
    """``YYYY-MM-DD`` → :class:`datetime.date`. 0-padding 을 정규식이 강제(``2026-8-3`` 거부)."""
    if not isinstance(value, str) or _DATE_RE.fullmatch(value) is None:
        raise RebalanceError(f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}")
    try:
        return date.fromisoformat(value)
    except ValueError as exc:
        raise RebalanceError(
            f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}"
        ) from exc


def _year_month(value: object, name: str) -> str:
    if not isinstance(value, str) or _MONTH_RE.fullmatch(value) is None:
        raise RebalanceError(f"{name} must be a year-month (YYYY-MM), got {value!r}")
    try:
        date.fromisoformat(f"{value}-01")
    except ValueError as exc:
        raise RebalanceError(f"{name} must be a year-month (YYYY-MM), got {value!r}") from exc
    return value


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 달력 (단순 — KR 휴장일 미반영)
# ══════════════════════════════════════════════════════════════════════════════════════

def _is_open_day(day: date, calendar: TradingDayCalendar | None) -> bool:
    """그 날이 거래일인가. 캘린더 미주입/모름/조회실패 → **주말 근사 폴백**(원칙 A — 모름을 휴장으로
    날조하지 않는다). 캘린더가 있으면 공휴일까지 반영해 창이 실제 거래일에 맞는다."""
    if day.weekday() >= 5:
        return False
    if calendar is None:
        return True
    try:
        return calendar.is_open_day(day.strftime("%Y%m%d")) is not False
    except Exception:      # 캘린더 어댑터 예외가 순수 함수를 죽이지 않는다(요일-only 폴백)
        return True


def last_weekdays_of_month(
    day: date, count: int, *, calendar: TradingDayCalendar | None = None
) -> tuple[date, ...]:
    """그 달의 **마지막 ``count`` 개 거래일**을 오름차순으로. ``count=0`` 이면 빈 tuple.

    ``calendar`` 를 주면 KR 휴장일까지 반영한다(러너가 XKRX 어댑터를 공급 —
    ``trade.shared.kr_calendar.xkrx_calendar_or_none``, 2026-08-17 이관 전 이름은 ``idle_policy``
    경유였고 그 경로도 여전히 같은 객체를 가리킨다). 미주입이면 **주말만 제외하는 근사**이고, 공휴일이 말일에
    걸리면 실제 마지막 거래일보다 창이 하루 이틀 어긋난다(:data:`MONTH_END_CALENDAR_NOTE`) —
    그 사실을 숨기지 않고 plan 의 notes 로 함께 내보낸다.
    """
    if isinstance(count, bool) or not isinstance(count, int) or count < 0:
        raise RebalanceError(f"count must be an integer >= 0, got {count!r}")
    if not isinstance(day, date):
        raise RebalanceError(f"day must be a date, got {day!r}")
    if count == 0:
        return ()
    first_of_next = (
        date(day.year + 1, 1, 1) if day.month == 12 else date(day.year, day.month + 1, 1)
    )
    cursor = first_of_next - timedelta(days=1)
    found: list[date] = []
    while len(found) < count and cursor.month == day.month:
        if _is_open_day(cursor, calendar):
            found.append(cursor)
        cursor -= timedelta(days=1)
    return tuple(reversed(found))


def in_month_end_window(
    day: date, *, trading_days: int, calendar: TradingDayCalendar | None = None
) -> bool:
    """``day`` 가 그 달의 마지막 ``trading_days`` 거래일 안에 있나(§KP ⑤ 월말/분기말 회피)."""
    return day in last_weekdays_of_month(day, trading_days, calendar=calendar)


def is_non_trading_day(day: date, *, calendar: TradingDayCalendar | None = None) -> bool:
    """거래일이 **아닌가**(주말 또는 확정 휴장). 캘린더 미주입이면 주말만 판정한다."""
    return not _is_open_day(day, calendar)


def is_weekend(day: date) -> bool:
    """주말인가. 휴장일은 모른다 — 캘린더 인지 판정은 :func:`is_non_trading_day` 를 쓴다."""
    return day.weekday() >= 5


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 제안 계약
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class RebalanceProposal:
    """한 종목의 리밸런스 제안 1건. **주문이 아니다** — 수량·호가·주문유형이 없다.

    ``proposed_frac`` = 목적지 비중이고 행동마다 뜻이 다르다(위 모듈 docstring 의 비대칭): 매수는
    **목표 비중**(§⑥ 적립), 감축은 **승자 트림 상한 10%**(§③). 회전율 캡에 잘리면 그만큼만 가는
    부분 제안이 되고(``partial_capped``) 원래 목적지는 ``uncapped_proposed_frac`` 에 남는다.
    ``notional_krw`` = ``|proposed_frac - current_frac| × equity_krw`` 로 항상 목적지와 일치한다.

    ``suppressed`` = "지금은 집행하지 않는다"이고 제안 자체는 남는다. 사유는
    :data:`SUPPRESS_REASONS` 기계 코드이며 사람이 읽을 문구는 :data:`SUPPRESS_REASON_TEXT` 에 있다.
    """

    symbol: str
    sleeve: str | None
    action: str
    current_frac: float
    target_frac: float
    proposed_frac: float
    notional_krw: float
    reason: str
    suppressed: bool = False
    suppress_reason: str | None = None
    partial_capped: bool = False
    uncapped_proposed_frac: float | None = None

    def __post_init__(self) -> None:
        if self.action not in (ACTION_BUY, ACTION_TRIM):
            raise RebalanceError(
                f"proposal.action must be {ACTION_BUY!r} or {ACTION_TRIM!r}, got {self.action!r}"
            )
        if self.reason not in PROPOSAL_REASONS:
            raise RebalanceError(
                f"proposal.reason must be one of {sorted(PROPOSAL_REASONS)}, got {self.reason!r}"
            )
        if self.suppressed and self.suppress_reason not in SUPPRESS_REASONS:
            raise RebalanceError(
                "suppressed proposal must carry a suppress_reason from "
                f"{sorted(SUPPRESS_REASONS)}, got {self.suppress_reason!r}"
            )
        if not self.suppressed and self.suppress_reason is not None:
            raise RebalanceError(
                "non-suppressed proposal must not carry a suppress_reason: "
                f"{self.suppress_reason!r}"
            )
        if self.partial_capped and self.uncapped_proposed_frac is None:
            raise RebalanceError(
                "partial_capped proposal must keep uncapped_proposed_frac "
                "(얼마를 못 갔는지가 사라지면 부분 집행이 완전 집행처럼 읽힌다)"
            )

    @property
    def suppress_text(self) -> str | None:
        """사람이 읽을 억제 사유(없으면 None)."""
        if self.suppress_reason is None:
            return None
        return SUPPRESS_REASON_TEXT.get(self.suppress_reason, self.suppress_reason)

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "sleeve": self.sleeve,
            "action": self.action,
            "current_frac": self.current_frac,
            "target_frac": self.target_frac,
            "proposed_frac": self.proposed_frac,
            "notional_krw": self.notional_krw,
            "reason": self.reason,
            "suppressed": self.suppressed,
            "suppress_reason": self.suppress_reason,
            "suppress_text": self.suppress_text,
            "partial_capped": self.partial_capped,
            "uncapped_proposed_frac": self.uncapped_proposed_frac,
        }


@dataclass(frozen=True)
class RebalancePlan:
    """한 거래일의 제안 묶음 + 판정에 쓴 입력 echo + 한계 notes.

    🔴 **집행기는 반드시 :attr:`actionable` 만 소비한다.** ``proposals`` 는 억제분까지 담은 **전체
    기록**이다(왜 안 했는지를 남기는 것이 이 산출의 목적) — 그것을 그대로 주문으로 바꾸면 현금 없이
    사고 캡을 넘겨 판다.

    집계(``total_*_notional_krw``)도 억제되지 않은 제안만 센다 — 억제분까지 더하면 "오늘 얼마
    움직인다"가 거짓이 된다. 억제분의 존재는 ``suppressed_count`` 와 각 제안의 사유로 남는다.

    ``untargeted_symbols`` / ``over_band_unproposed`` / ``inconsistent_rows`` 는 **제안하지 않기로
    한 것들의 열거**다. 계수와 제안 수가 맞지 않는 것이 정상이며(제안 0 + 열거 N), 그 괴리가 곧
    "봤지만 손대지 않았다"는 기록이다 — 숨기면 다음 세션이 같은 조사를 반복한다.
    """

    trade_date: str
    equity_krw: float
    cash_krw: float
    proposals: tuple[RebalanceProposal, ...]
    untargeted_symbols: tuple[str, ...]
    over_band_unproposed: tuple[str, ...]
    inconsistent_rows: tuple[str, ...]
    total_buy_notional_krw: float
    total_trim_notional_krw: float
    suppressed_count: int
    month_end_suppressed: bool
    month_end_window_trading_days: int
    non_trading_date: bool
    turnover_cap_frac: float
    turnover_cap_status: str
    month_sold_frac: float | None
    min_proposal_notional_krw: float
    mark_asof: str | None = None
    unmarked_position_count: int | None = None
    notes: tuple[str, ...] = ()

    @property
    def actionable(self) -> tuple[RebalanceProposal, ...]:
        """지금 집행 대상인 제안(억제분 제외). **집행기가 소비해야 하는 유일한 목록**이다."""
        return tuple(p for p in self.proposals if not p.suppressed)

    def to_dict(self) -> dict[str, Any]:
        return {
            "trade_date": self.trade_date,
            "equity_krw": self.equity_krw,
            "cash_krw": self.cash_krw,
            "proposals": [p.to_dict() for p in self.proposals],
            "untargeted_symbols": list(self.untargeted_symbols),
            "over_band_unproposed": list(self.over_band_unproposed),
            "inconsistent_rows": list(self.inconsistent_rows),
            "total_buy_notional_krw": self.total_buy_notional_krw,
            "total_trim_notional_krw": self.total_trim_notional_krw,
            "suppressed_count": self.suppressed_count,
            "month_end_suppressed": self.month_end_suppressed,
            "month_end_window_trading_days": self.month_end_window_trading_days,
            "non_trading_date": self.non_trading_date,
            "turnover_cap_frac": self.turnover_cap_frac,
            "turnover_cap_status": self.turnover_cap_status,
            "month_sold_frac": self.month_sold_frac,
            "min_proposal_notional_krw": self.min_proposal_notional_krw,
            "mark_asof": self.mark_asof,
            "unmarked_position_count": self.unmarked_position_count,
            "notes": list(self.notes),
        }


@dataclass
class _Draft:
    """조립 중인 제안(억제·부분절단이 여러 단계에 걸쳐 붙으므로 가변). 마지막에 frozen 으로 굳힌다."""

    symbol: str
    sleeve: str | None
    action: str
    current_frac: float
    target_frac: float
    proposed_frac: float
    notional_krw: float
    drift_pp: float
    reason: str
    suppressed: bool = False
    suppress_reason: str | None = None
    partial_capped: bool = False
    uncapped_proposed_frac: float | None = None

    @property
    def frac_delta(self) -> float:
        """이 제안이 움직이는 비중(부호 없음)."""
        return abs(self.proposed_frac - self.current_frac)

    def suppress(self, reason: str) -> None:
        """첫 사유가 이긴다 — 나중 단계가 더 구체적인 사유를 덮어쓰지 않게."""
        if not self.suppressed:
            self.suppressed = True
            self.suppress_reason = reason

    def freeze(self) -> RebalanceProposal:
        return RebalanceProposal(
            symbol=self.symbol,
            sleeve=self.sleeve,
            action=self.action,
            current_frac=round(self.current_frac, 8),
            target_frac=round(self.target_frac, 8),
            proposed_frac=round(self.proposed_frac, 8),
            notional_krw=round(self.notional_krw, 4),
            reason=self.reason,
            suppressed=self.suppressed,
            suppress_reason=self.suppress_reason,
            partial_capped=self.partial_capped,
            uncapped_proposed_frac=(
                None if self.uncapped_proposed_frac is None
                else round(self.uncapped_proposed_frac, 8)
            ),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 제안 생성 (§KP ③⑤⑥)
# ══════════════════════════════════════════════════════════════════════════════════════

def _equity_mismatch(row: DriftRow, equity: float) -> bool:
    """이 행이 ``equity`` 와 **다른 자본**을 가리키나. 참이면 plan 의 금액 전체가 거짓이다.

    자본은 행마다 다른 값이 아니라 **plan 단위 입력**이라, 한 행에서라도 어긋나면 그 plan 의 모든
    notional 이 틀린 자본으로 계산된 것이다 — 그래서 이것만은 행 격리가 아니라 plan 전체 보류로
    처리한다(§규칙 8의 행 격리는 행마다 다를 수 있는 결함에 적용된다).

    ⚠️ **탐지 한계**: 보유가치 0 인 행(NOT_HELD)은 어떤 자본을 곱해도 0 이라 증거를 주지 못한다.
    전 행이 미보유면 자본이 틀려도 여기서 잡히지 않는다.
    """
    if not math.isfinite(row.current_frac) or not math.isfinite(row.current_value_krw):
        return True
    # 허용 잔차 = 행의 반올림(current_frac 8자리 · current_value_krw 4자리)만.
    return abs(row.current_frac * equity - row.current_value_krw) > equity * 1e-7 + 1e-3


def _row_flaw(row: DriftRow) -> str | None:
    """그 행 하나만의 자기모순(없으면 None). **격리용** — 발견해도 plan 전체를 죽이지 않는다.

    ①**수치 필드가 비유한**(NaN/inf) — ``DriftRow`` 는 dataclass 라 생성 시 검증이 없고, 호출자가
      만든 행이나 손상 원장에서 온 값이 그대로 들어온다. NaN 목표는 모든 비교를 False 로 만들어
      **조용히 제안에서 빠지거나**(밴드 비교 False) 금액이 NaN 인 제안을 만든다.
    ②목표가 원장의 단일종목 진입 캡을 넘는다(``PortfolioTarget`` 이 애초에 막는 값)
    ③밴드가 음수다(``compute_drift`` 는 항상 > 0 을 낸다).
    """
    for name in ("target_frac", "current_frac", "current_value_krw", "drift_pp", "band_pp"):
        value = getattr(row, name)
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(
            float(value)
        ):
            return f"{name}({value!r})가 유한 수치가 아니다"
    if row.target_frac < 0.0 or row.current_frac < 0.0:
        return f"비중이 음수다(target={row.target_frac} current={row.current_frac})"
    if row.target_frac > SINGLE_NAME_ENTRY_CAP_FRAC + _FRAC_EPSILON:
        return f"목표({row.target_frac})가 단일종목 진입 캡({SINGLE_NAME_ENTRY_CAP_FRAC})을 넘는다"
    if row.band_pp < 0.0:
        return f"밴드({row.band_pp}%p)가 음수다"
    return None


def _apply_cost_threshold(drafts: Iterable[_Draft], minimum: float) -> None:
    """최소 금액 문턱 — 비용 대비 무의미한 먼지 제안 억제(멱등: 이미 억제된 것은 건드리지 않는다)."""
    for draft in drafts:
        if draft.suppressed:
            continue
        if draft.notional_krw < minimum - _KRW_EPSILON:
            draft.suppress(SUPPRESS_BELOW_COST_THRESHOLD)


def build_rebalance_plan(
    drift_rows: Iterable[DriftRow],
    *,
    equity_krw: float,
    cash_krw: float,
    trade_date: str,
    month_sold_frac: float | None = None,
    turnover_cap_frac: float = CORE_MONTHLY_TURNOVER_CAP_FRAC,
    month_end_avoid_trading_days: int = DEFAULT_MONTH_END_AVOID_TRADING_DAYS,
    min_proposal_notional_krw: float = MIN_PROPOSAL_NOTIONAL_KRW,
    winner_trim_trigger_frac: float = WINNER_TRIM_TRIGGER_FRAC,
    winner_trim_target_frac: float = WINNER_TRIM_TARGET_FRAC,
    mark_asof: str | None = None,
    unmarked_position_count: int | None = None,
    calendar: TradingDayCalendar | None = None,
) -> RebalancePlan:
    """드리프트 행 → 리밸런스 **제안** (주문 아님 · 순수 함수 · I/O 0).

    🔴 **이 시그니처에 평단·수익률 순위·미실현 손익이 없는 것이 계약이다**(§KP ⑥). 인자를 늘릴 때
    그 계열을 추가하면 매도 하드 차단이 무너진다 — 테스트가 파라미터 이름 집합을 잠그고 있다.

    규칙(각 항이 ``flow_V2/strategy/plan.md`` §KP 의 한 줄에 대응한다):

      1. **매수 = 목표까지**(§⑥ "현금 도착 즉시 투입 · (목표비중-현재비중)×자본"). 밴드는 "지금
         움직일 만큼 벌어졌나"의 문턱으로만 쓴다(``exceeds_band`` ∧ 드리프트 < 0 → 제안).
      2. **감축 = 승자 트림 전용**(§③ "평가익 성장분은 15% 초과 시만 10%로 트림 · 승자 강제매도
         금지"). 트리거는 **비중 그 자체**(``current_frac > winner_trim_trigger_frac``)이고 밴드와
         독립이다 — 집중 상한이 밴드를 넓게 잡았다고 풀리면 안 된다. 밴드만 넘긴 오버웨이트는
         제안하지 않고 ``over_band_unproposed`` 로 열거한다.
      3. **신규 현금은 최대 언더웨이트 먼저**(§⑤ 회전율 0 리밸런싱). 매수 제안을 드리프트 오름차순
         (가장 모자란 종목 먼저)으로 세우고, 누적 notional 이 ``cash_krw`` 를 넘는 지점부터 억제한다.
      4. **회전율 하드 캡은 감축에만**(§⑤ · 위 상수 주석). ``month_sold_frac`` 이 None 이면 감축을
         **전부 억제**한다(fail-closed). 캡 잔여가 제안보다 작으면 전무가 아니라 **잔여만큼 부분
         제안**(``partial_capped``)으로 낸다 — 15%→10% 트림(5%p)이 월 3% 캡에 영구 봉쇄되지 않게.
      5. **비거래일·월말/분기말 회피**: ``trade_date`` 가 주말이거나 그 달 마지막 N 평일 안이면 plan
         전체를 억제한다(제안은 남기고 전부 suppressed).
      6. **최소 금액 문턱**: ``min_proposal_notional_krw`` 미만 제안은 억제(소액 재발화 차단).
      7. **UNTARGETED 보유는 제안하지 않는다** — 목표 없는 보유(예: 단타 sleeve 잔여)의 처분은 단타
         book 관리 루프 소유다. 다만 ``untargeted_symbols`` 로 **열거는 한다**(숨기지 않는다).
      8. **자기모순 행은 그 행만 격리**(``inconsistent_row``) — 한 행이 이상하다고 plan 전체를 예외로
         날리지 않는다(그날 리밸런스가 통째로 사라지는 것이 더 큰 사고다).

    ``equity_krw`` 는 드리프트 행을 만들 때 쓴 것과 **같은 자본**이어야 한다. 다르면 비중과 금액이
    서로 다른 시점을 가리키므로 행마다 대조해 격리한다(전량 불일치면 전 제안이 억제된다).

    ``mark_asof``·``unmarked_position_count`` 는 **검증 없이 실어 나르는** provenance 다(제안이 어느
    시점 시세로 만들어졌는지, 값 없는 보유가 몇 건이었는지). 이 모듈은 그 값을 판정에 쓰지 않는다.
    """
    equity = _positive(equity_krw, "equity_krw")
    cash = _non_negative(cash_krw, "cash_krw")
    day = _calendar_date(trade_date, "trade_date")
    cap = _positive(turnover_cap_frac, "turnover_cap_frac")
    minimum = _non_negative(min_proposal_notional_krw, "min_proposal_notional_krw")
    trim_trigger = _positive(winner_trim_trigger_frac, "winner_trim_trigger_frac")
    trim_target = _positive(winner_trim_target_frac, "winner_trim_target_frac")
    if trim_target >= trim_trigger:
        raise RebalanceError(
            f"winner_trim_target_frac({trim_target}) must be < winner_trim_trigger_frac"
            f"({trim_trigger}) — 트림 목적지가 트리거보다 높으면 감축이 증량이 된다"
        )
    if (
        isinstance(month_end_avoid_trading_days, bool)
        or not isinstance(month_end_avoid_trading_days, int)
        or month_end_avoid_trading_days < 0
    ):
        raise RebalanceError(
            "month_end_avoid_trading_days must be an integer >= 0, got "
            f"{month_end_avoid_trading_days!r}"
        )
    sold = None if month_sold_frac is None else _non_negative(month_sold_frac, "month_sold_frac")

    rows = tuple(drift_rows)
    seen: set[str] = set()
    for index, row in enumerate(rows):
        if not isinstance(row, DriftRow):
            raise RebalanceError(
                f"drift_rows[{index}] must be a DriftRow, got {type(row).__name__}"
            )
        if row.symbol in seen:
            raise RebalanceError(
                f"drift_rows has duplicate symbol {row.symbol!r} — 같은 종목이 두 번 들어오면 "
                "제안 금액이 이중 계상된다"
            )
        seen.add(row.symbol)

    untargeted = tuple(sorted(r.symbol for r in rows if r.status == DRIFT_UNTARGETED))

    buys: list[_Draft] = []
    trims: list[_Draft] = []
    over_band: list[str] = []
    inconsistent: list[str] = []
    equity_mismatch: list[str] = []
    for row in rows:
        if _equity_mismatch(row, equity):
            equity_mismatch.append(row.symbol)
        flaw = _row_flaw(row)
        if flaw is not None:
            inconsistent.append(row.symbol)
        if row.status == DRIFT_UNTARGETED:
            continue                                    # 규칙 7 — 열거만
        if row.current_frac > trim_trigger:             # 규칙 2 — §③ 승자 트림(밴드 독립)
            draft = _Draft(
                symbol=row.symbol, sleeve=row.sleeve, action=ACTION_TRIM,
                current_frac=row.current_frac, target_frac=row.target_frac,
                proposed_frac=trim_target,
                notional_krw=(row.current_frac - trim_target) * equity,
                drift_pp=row.drift_pp, reason=REASON_WINNER_TRIM,
            )
            trims.append(draft)
        elif row.exceeds_band and row.drift_pp < 0.0:   # 규칙 1 — §⑥ 적립(목표까지)
            draft = _Draft(
                symbol=row.symbol, sleeve=row.sleeve, action=ACTION_BUY,
                current_frac=row.current_frac, target_frac=row.target_frac,
                proposed_frac=row.target_frac,
                notional_krw=(row.target_frac - row.current_frac) * equity,
                drift_pp=row.drift_pp,
                reason=(
                    REASON_ACCUMULATE_NOT_HELD if row.status == DRIFT_NOT_HELD
                    else REASON_ACCUMULATE_UNDERWEIGHT
                ),
            )
            buys.append(draft)
        else:
            if row.exceeds_band and row.drift_pp > 0.0:
                over_band.append(row.symbol)            # 규칙 2 — 승자 보유(제안 없음·열거)
            continue
        # 방향 불변식(규칙 8): 매수는 목적지가 현재보다 위, 감축은 아래여야 한다. 반올림 잔차를
        # 양방향 epsilon 으로 대칭 흡수하고, 그래도 어긋나면 **그 행만** 격리한다(전체 예외 금지).
        moved_up = draft.proposed_frac > draft.current_frac + _FRAC_EPSILON
        moved_down = draft.proposed_frac < draft.current_frac - _FRAC_EPSILON
        if (draft.action == ACTION_BUY and not moved_up) or (
            draft.action == ACTION_TRIM and not moved_down
        ):
            if row.symbol not in inconsistent:
                inconsistent.append(row.symbol)
            draft.notional_krw = abs(draft.proposed_frac - draft.current_frac) * equity
            draft.suppress(SUPPRESS_INCONSISTENT_ROW)
        elif flaw is not None:
            draft.suppress(SUPPRESS_INCONSISTENT_ROW)

    # 자본 불일치는 **plan 단위 결함**이다: 한 행에서라도 증거가 나오면 이 plan 의 모든 금액이 틀린
    # 자본으로 계산된 것이라 전 제안을 보류한다(행 격리로는 잘못된 금액이 그대로 나간다).
    if equity_mismatch:
        for draft in (*buys, *trims):
            draft.suppress(SUPPRESS_INCONSISTENT_ROW)
        for symbol in equity_mismatch:
            if symbol not in inconsistent:
                inconsistent.append(symbol)

    # 규칙 3 정렬: 가장 모자란 종목 먼저(drift_pp 오름차순), 동률은 심볼로 결정론 고정.
    buys.sort(key=lambda d: (d.drift_pp, d.symbol))
    # 감축은 가장 뚱뚱한 종목 먼저(현재 비중 내림차순) — 캡에 잘려도 집중이 큰 쪽부터 줄인다.
    trims.sort(key=lambda d: (-d.current_frac, d.symbol))

    # ── 규칙 6(선): 먼지 제안은 현금·캡을 먹기 전에 먼저 뺀다 ──────────────────────
    _apply_cost_threshold((*buys, *trims), minimum)

    # ── 규칙 3: 현금 예산 walk(매수만 — 감축은 현금과 무관) ────────────────────────
    # 넘는 지점부터 **뒤 전부** 억제한다(작은 제안을 끼워 넣어 예산을 채우지 않는다) — 그렇게 하면
    # "최대 언더웨이트 먼저"라는 우선순위가 금액 맞추기에 밀린다.
    spent = 0.0
    for draft in buys:
        if draft.suppressed:
            continue
        remaining_cash = cash - spent
        if draft.notional_krw > remaining_cash + _KRW_EPSILON:
            # **부분 적립**(§⑥ "현금 도착 즉시 투입"): 현금이 이 제안 전액에 못 미쳐도 남은 만큼은
            # 넣는다. 전부 억제하면 목표 4%(80만원) 짜리 종목은 현금이 80만원에 이를 때까지 **한 주도**
            # 못 사고, 그 사이 현금은 dry powder 로 놀게 된다(§① 이 금지한 상태). 단 문턱 미만으로
            # 쪼개지는 않는다 — 그건 먼지 제안이라 규칙 6이 어차피 억제한다.
            if remaining_cash >= minimum - _KRW_EPSILON and remaining_cash > _KRW_EPSILON:
                draft.uncapped_proposed_frac = draft.proposed_frac
                draft.proposed_frac = draft.current_frac + remaining_cash / equity
                draft.notional_krw = remaining_cash
                draft.partial_capped = True
                spent = cash
                continue
            draft.suppress(SUPPRESS_CASH_EXHAUSTED)
            continue
        spent += draft.notional_krw

    # ── 규칙 4: 회전율 캡 walk(감축만 — 매수는 §⑤ 신규 현금 면제) ─────────────────
    live_trims = [d for d in trims if not d.suppressed]
    capped = False
    if sold is None:
        turnover_status = TURNOVER_CAP_UNKNOWN
        for draft in live_trims:
            # fail-closed: 하드 캡의 분자를 모르면 "아마 여유 있겠지"로 팔지 않는다.
            draft.suppress(SUPPRESS_TURNOVER_UNKNOWN)
    else:
        remaining = max(0.0, cap - sold)
        for draft in live_trims:
            delta = draft.frac_delta
            if remaining <= _FRAC_EPSILON:
                draft.suppress(SUPPRESS_TURNOVER_CAP)
                capped = True
            elif delta <= remaining + _FRAC_EPSILON:
                remaining -= delta
            else:
                # 부분 집행: 캡 잔여만큼만 줄인다(전부-아니면-전무 금지 — 5%p 트림이 3% 캡에
                # 영구 봉쇄되면 집중이 영원히 안 풀린다).
                draft.uncapped_proposed_frac = draft.proposed_frac
                draft.proposed_frac = draft.current_frac - remaining
                draft.notional_krw = remaining * equity
                draft.partial_capped = True
                remaining = 0.0
                capped = True
        turnover_status = TURNOVER_CAP_CAPPED if capped else TURNOVER_CAP_OK
    # 부분 절단된 제안이 문턱 아래로 내려갔을 수 있다 → 같은 문턱을 다시 적용(멱등).
    _apply_cost_threshold(trims, minimum)

    # ── 규칙 5: 비거래일·월말/분기말 회피(plan 전체) ───────────────────────────────
    weekend = is_non_trading_day(day, calendar=calendar)
    month_end = in_month_end_window(
        day, trading_days=month_end_avoid_trading_days, calendar=calendar
    )
    if weekend:
        for draft in (*buys, *trims):
            draft.suppress(SUPPRESS_NON_TRADING_DATE)
    if month_end:
        for draft in (*buys, *trims):
            draft.suppress(SUPPRESS_MONTH_END)

    notes: list[str] = []
    if weekend:
        notes.append(
            "거래일이 아니다(주말"
            + ("·휴장" if calendar is not None else "")
            + ") — 오늘은 전 제안을 집행하지 않는다."
        )
    if month_end:
        notes.append(
            f"월말/분기말 회피 창(그 달 마지막 {month_end_avoid_trading_days} 평일)이라 오늘은 "
            "전 제안을 집행하지 않는다."
        )
    if calendar is None:
        notes.append(MONTH_END_CALENDAR_NOTE)
    if sold is None and trims:
        notes.append(
            "이번 달 매도 비중이 미상이라 회전율 하드 캡을 판정할 수 없다 — 감축 제안을 전부 "
            "보류했다(통과로 강등하지 않는다)."
        )
    if over_band:
        notes.append(f"{OVER_BAND_UNPROPOSED_NOTE} 해당 {len(over_band)}종목: {list(over_band)}")
    if untargeted:
        notes.append(
            f"목표 없는 보유 {len(untargeted)}종목은 제안 대상이 아니다(단타 book 관리 루프 소유) — "
            "열거만 한다. 이 보유의 평가액은 여전히 자본 분모에 들어가 다른 종목의 비중을 희석한다."
        )
    if equity_mismatch:
        notes.append(
            f"드리프트 행 {len(equity_mismatch)}건의 보유가치가 equity_krw={equity} 와 다른 자본을 "
            f"가리킨다: {list(equity_mismatch)}. 자본은 plan 단위 입력이라 이 경우 **모든** 금액이 "
            "거짓이므로 전 제안을 보류했다. 미보유(보유가치 0) 행은 이 검사에 증거를 주지 못한다."
        )
    row_only = [s for s in inconsistent if s not in equity_mismatch]
    if row_only:
        notes.append(
            f"자기모순 드리프트 행 {len(row_only)}건을 격리했다(그 행만 제안 억제 · plan 은 유지): "
            f"{row_only}. 같은 자본·같은 스냅샷에서 행을 다시 만들어 확인한다."
        )
    if (
        isinstance(unmarked_position_count, int)
        and not isinstance(unmarked_position_count, bool)
        and unmarked_position_count > 0
    ):
        notes.append(
            f"시가 미확보 보유 {unmarked_position_count}건이 있다고 호출부가 알렸다 — 비중 분모와 "
            "행 값이 그만큼 불완전하다(이 모듈은 그 값을 검증하지 않고 그대로 전달한다)."
        )

    proposals = tuple(d.freeze() for d in (*buys, *trims))
    total_buy = math.fsum(
        p.notional_krw for p in proposals if p.action == ACTION_BUY and not p.suppressed
    )
    total_trim = math.fsum(
        p.notional_krw for p in proposals if p.action == ACTION_TRIM and not p.suppressed
    )
    return RebalancePlan(
        trade_date=trade_date,
        equity_krw=equity,
        cash_krw=cash,
        proposals=proposals,
        untargeted_symbols=untargeted,
        over_band_unproposed=tuple(over_band),
        inconsistent_rows=tuple(inconsistent),
        total_buy_notional_krw=round(total_buy, 4),
        total_trim_notional_krw=round(total_trim, 4),
        suppressed_count=sum(1 for p in proposals if p.suppressed),
        month_end_suppressed=month_end,
        month_end_window_trading_days=month_end_avoid_trading_days,
        non_trading_date=weekend,
        turnover_cap_frac=cap,
        turnover_cap_status=turnover_status,
        month_sold_frac=sold,
        min_proposal_notional_krw=minimum,
        mark_asof=mark_asof,
        unmarked_position_count=unmarked_position_count,
        notes=tuple(notes),
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 월간 회전율 집계 (core 체결 원장 → 편측 비중)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class _TradeFlow:
    """한 trade 의 월 귀속 매수·매도 금액. 분해가 불가능하면 이 객체를 만들지 않는다(None)."""

    month: str
    bought_krw: float
    sold_krw: float


def _month_of(ts: object) -> str | None:
    """ISO 타임스탬프 → ``YYYY-MM``. 형식이 아니면 None(추정 금지)."""
    if not isinstance(ts, str) or len(ts) < 7:
        return None
    head = ts[:7]
    return head if _MONTH_RE.fullmatch(head) is not None else None


def _trade_months(trade: ClosedTrade) -> set[str]:
    """이 trade 가 건드리는 달 전부(진입 결정·모든 fill·청산 결정). 판독 불가는 제외."""
    months: set[str] = set()
    for ts in (
        trade.entry.entry_decision_ts,
        *(f.ts for f in trade.fills),
        trade.outcome.exit_decision_ts if trade.outcome is not None else None,
    ):
        month = _month_of(ts)
        if month is not None:
            months.add(month)
    return months


def _decompose_trade(trade: ClosedTrade) -> _TradeFlow | None:
    """한 trade 를 (달, 매수금액, 매도금액)으로 분해. **증명 가능할 때만** 값을 낸다(아니면 None).

    ⚠️ 왜 side 로 나누지 못하나(실측): 저널은 진입 fill 과 청산 fill 을 **둘 다 ``side=LONG``** 으로
    적는다(``trade/infra/runtime/shadow_lifecycle.py`` 의 ``_emit_fill`` 기본값 ·
    ``trade/infra/runtime/trade_journal_sink.py:326``). ``ClosedTrade.fills`` 는 두 종류를 섞어 담고
    (``closed_trade_builder._assemble_one``) 구분 필드가 없다 — 그래서 side 로 매수/매도를 나눌 수 없다.

    대신 회계 항등식으로 분해한다:

      · 매도 = ``outcome.closed_qty × outcome.exit_avg_fill_price_krw``
        (두 값 모두 **전 청산 leg 누적**이다 — ``trade_journal_sink._build_closed_outcome`` docstring)
      · 매수 = ``Σ(fill.qty × fill.price_krw) - 매도``

    None(분해 불가)을 내는 경우 — 전부 "모르는 것을 0 으로 적지 않기" 위해서다:
      · 여러 달에 걸친 trade(진입·fill·청산의 달이 하나가 아님) → 어느 달의 매수인지 증명 불가.
      · 미청산(OPEN)인데 fill 이 2건 이상 → 부분청산이 섞였을 수 있는데 구분할 수 없다.
      · 청산 표시인데 outcome 이 없거나 ``exit_avg_fill_price_krw`` 부재 · 매수 잔차 음수(원장 모순).
      · fill 의 수량·가격이 음수/비유한.

    ⚠️ **추론 1개**: 미청산 + fill 1건이면 그 fill 을 진입으로 본다(청산 fill 은 진입 fill 없이 존재할
    수 없으므로). 진입 fill 이 유실된 손상 원장에서는 이 추론이 틀릴 수 있고, 틀리는 방향은 매수
    **과대계상** = 회전율 캡을 더 일찍 거는 보수적 방향이다.
    """
    months = _trade_months(trade)
    if len(months) != 1:
        return None
    month = next(iter(months))

    fills_notional = 0.0
    for fill in trade.fills:
        if isinstance(fill.qty, bool) or not isinstance(fill.qty, int) or fill.qty < 0:
            return None
        price = fill.price_krw
        if not isinstance(price, (int, float)) or isinstance(price, bool):
            return None
        if not math.isfinite(float(price)) or float(price) < 0.0:
            return None
        fills_notional += float(price) * fill.qty

    outcome = trade.outcome
    if trade.status is TradeStatus.CLOSED or outcome is not None:
        if outcome is None:
            return None                     # CLOSED 인데 청산 기록이 없다 = 분해 기준 부재
        exit_avg = outcome.exit_avg_fill_price_krw
        if (
            exit_avg is None
            or not isinstance(exit_avg, (int, float))
            or isinstance(exit_avg, bool)
            or not math.isfinite(float(exit_avg))
            or float(exit_avg) < 0.0
            or outcome.closed_qty <= 0
        ):
            return None
        sold = float(exit_avg) * outcome.closed_qty
        bought = fills_notional - sold
        if bought < -_KRW_EPSILON:
            return None                     # 원장 모순(청산 금액이 전체 fill 합보다 크다)
        return _TradeFlow(month=month, bought_krw=max(bought, 0.0), sold_krw=sold)

    # 미청산: 청산 금액 기준이 없어 fill 을 나눌 수 없다. 위 추론이 성립하는 두 경우만 값을 낸다.
    if not trade.fills:
        return _TradeFlow(month=month, bought_krw=0.0, sold_krw=0.0)
    if len(trade.fills) == 1:
        return _TradeFlow(month=month, bought_krw=fills_notional, sold_krw=0.0)
    return None


def monthly_turnover_from_closed_trades(
    closed_trades: ClosedTradeBuildResult | Iterable[ClosedTrade],
    *,
    equity_krw: float,
    year_month: str,
    diagnostics: Iterable[ClosedTradeDiagnostic] = (),
    skipped_trade_total: int = 0,
) -> tuple[float | None, float | None]:
    """그 달의 **편측 회전율**(매수 비중, 매도 비중). 증명 못 하는 것이 하나라도 있으면 ``(None, None)``.

    입력은 **core 전용 체결 원장(KP-3d)** 의 trade 다. shadow 단타 book 의 ``ClosedTrade`` 를 넣고
    그 결과를 core 캡(:data:`CORE_MONTHLY_TURNOVER_CAP_FRAC`)에 먹이지 말 것 — 다른 book 의 회전율로
    core 를 판정하게 된다(두 book 은 자본 버킷도 규칙도 다르다).

    반환값의 **매도 쪽만** :func:`build_rebalance_plan` 의 ``month_sold_frac`` 에 들어간다(매수는
    §⑤ 신규 현금 면제라 캡 분자가 아니다 — 매수 값은 보고·관측용이다). None = "미상"이고 그때
    plan 은 감축을 fail-closed 로 보류한다.

    **원장 손실 방어**: 조립 진단(``ClosedTradeBuildResult.diagnostics``)이 하나라도 있거나 조립에서
    누락된 trade 그룹이 있으면 즉시 ``(None, None)`` 이다. MALFORMED_FILL 하나가 곧 "그 trade 의 매수
    금액이 통째로 빠진 합계"이고 그런 합계로 캡을 판정하면 **캡을 뚫는 방향**으로 틀린다. 그래서
    ``ClosedTradeBuildResult`` 를 통째로 받는 경로를 1급으로 둔다(진단을 버리는 호출을 어렵게 만든다).

    산식·한계:
      · **분모 규약 = 그 달 첫 자본곡선 행의 자본(월초 자본)** 을 caller 가 넣는다. 일별 자본 변동은
        반영하지 않으므로 비중은 근사다 — 분모가 10% 크면 같은 거래의 회전율은 약 9%(1/1.1) 작게
        나온다. 캡 경계 근처에서는 이 선택만으로 판정이 뒤집힐 수 있다.
      · 분자 = :func:`_decompose_trade` 의 항등식 분해(진입·청산 fill 을 side 로 구분할 수 없다).
      · 입력은 그 달을 포함하는 **완전한** trade 목록이어야 한다. 부분 목록을 주면 반환된
        ``(0.0, 0.0)`` 은 "거래 없음"이 아니라 "못 본 것"이고, 그 차이를 이 함수는 알 수 없다.
      · 요청한 달을 건드리는 trade 중 하나라도 분해 불가면 두 값 모두 None 이다(부분 합계 = 과소
        보고 = 캡을 뚫는 방향).
    """
    equity = _positive(equity_krw, "equity_krw")
    month = _year_month(year_month, "year_month")

    if isinstance(closed_trades, ClosedTradeBuildResult):
        if tuple(diagnostics) or skipped_trade_total:
            raise RebalanceError(
                "ClosedTradeBuildResult 를 넘길 때는 diagnostics·skipped_trade_total 을 따로 주지 "
                "않는다 — 진단의 출처가 둘이 되면 어느 쪽이 진실인지 알 수 없다"
            )
        trades: Iterable[ClosedTrade] = closed_trades.trades
        found = tuple(closed_trades.diagnostics)
        skipped = closed_trades.skipped_trade_total
    else:
        trades = closed_trades
        found = tuple(diagnostics)
        skipped = skipped_trade_total
    if isinstance(skipped, bool) or not isinstance(skipped, int) or skipped < 0:
        raise RebalanceError(f"skipped_trade_total must be an integer >= 0, got {skipped!r}")
    if found or skipped:
        # 조립 단계에서 이미 표본이 샜다 — 그 위의 합계는 "적게 거래한 것처럼" 보이게 만든다.
        return (None, None)

    bought_krw = 0.0
    sold_krw = 0.0
    for index, trade in enumerate(trades):
        if not isinstance(trade, ClosedTrade):
            raise RebalanceError(
                f"closed_trades[{index}] must be a ClosedTrade, got {type(trade).__name__}"
            )
        flow = _decompose_trade(trade)
        if flow is None:
            if month in _trade_months(trade):
                return (None, None)         # 요청한 달에 영향이 있는데 분해 불가 = 미상
            continue                        # 다른 달만 건드리는 trade 의 모호함은 이 달과 무관
        if flow.month != month:
            continue
        bought_krw += flow.bought_krw
        sold_krw += flow.sold_krw
    return (round(bought_krw / equity, 8), round(sold_krw / equity, 8))


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 재평가 due 판정 (§KP ④ — 신호군별 시계 최소형)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class ReviewDue:
    """한 신호군의 재평가 필요 여부 + 사유(기계 코드).

    ``days_since`` = 마지막 재평가로부터 경과 **달력일**(한 번도 없으면 None · 미래 날짜면 음수 그대로).
    """

    signal: str
    due: bool
    horizon_days: int
    days_since: int | None
    reason: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "signal": self.signal,
            "due": self.due,
            "horizon_days": self.horizon_days,
            "days_since": self.days_since,
            "reason": self.reason,
        }


def review_due(
    *,
    last_reviewed_by_signal: Mapping[str, str | None],
    today: str,
) -> tuple[ReviewDue, ...]:
    """신호군별 재평가 due 판정. 순수 함수 — 시계열·캘린더를 읽지 않는다.

    시계 = :data:`REVIEW_HORIZON_DAYS`(모멘텀 30 · 퀄리티 182 · 밸류 365 **달력일**). 반환 순서는
    그 dict 순서(모멘텀·퀄리티·밸류)로 고정이다. ⚠️ [C] 인 것은 §KP ④의 자기상관 값(0.05/0.72/0.70+)과
    거기서 나오는 **순서**이지 이 숫자들이 아니다(월간/반기/연간의 달력일 근사 — 상수 주석 참조).

    판정:
      · 키가 없거나 값이 None → **due**(``never_reviewed``). "한 번도 안 봤다"를 "최근에 봤다"로
        강등하지 않는다.
      · 경과일 >= 시계 → due(``horizon_elapsed``) · 미만 → not due(``within_horizon``).
      · 마지막 재평가일이 오늘보다 미래 → due(``last_reviewed_in_future``). 시계 오염이거나 잘못
        기록된 원장이라 조용히 "최근에 봤다"로 취급하지 않는다.

    **이 함수에 없는 것**(§KP ④에는 있다): ①모멘텀 **재구성 분기**(점수 재평가는 월간이지만 실제
    편입·제외 재구성은 분기 축이다 — 목표 집합을 다시 짜는 경로라 KP-3b 소유) ②MSCI 식 변동성 급등
    임시 트리거(월 T-9일 · 3개월 실현변동성 변화 > 95백분위) ③보유 종목 실적발표일 강제 재평가.
    ②③은 실현변동성 시계열·실적 캘린더 배선이 필요하고 KP-3d 이후가 소유한다(없는 것을 있다고
    적지 않는다).
    """
    if not isinstance(last_reviewed_by_signal, Mapping):
        raise RebalanceError("last_reviewed_by_signal must be a mapping of signal -> date|None")
    unknown = sorted(set(last_reviewed_by_signal) - set(REVIEW_HORIZON_DAYS))
    if unknown:
        # 오타 키를 조용히 무시하면 그 신호군은 영원히 "한 번도 안 봤다"로 남아 매번 due 가 뜬다.
        raise RebalanceError(
            f"last_reviewed_by_signal has unknown signals {unknown} — "
            f"allowed: {sorted(REVIEW_HORIZON_DAYS)}"
        )
    today_date = _calendar_date(today, "today")

    rows: list[ReviewDue] = []
    for signal, horizon in REVIEW_HORIZON_DAYS.items():
        raw = last_reviewed_by_signal.get(signal)
        if raw is None:
            rows.append(ReviewDue(signal, True, horizon, None, REVIEW_NEVER))
            continue
        last = _calendar_date(raw, f"last_reviewed_by_signal[{signal}]")
        days = (today_date - last).days
        if days < 0:
            rows.append(ReviewDue(signal, True, horizon, days, REVIEW_FUTURE))
        elif days >= horizon:
            rows.append(ReviewDue(signal, True, horizon, days, REVIEW_ELAPSED))
        else:
            rows.append(ReviewDue(signal, False, horizon, days, REVIEW_WITHIN))
    return tuple(rows)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5-b. ACCUMULATE 재평가 스케줄 (STR-10 · `STRATEGY.md` §7-2)
# ══════════════════════════════════════════════════════════════════════════════════════
# §7-2: "편입 시 ``next_review_at``(90일)과 ``hard_review_at``(12개월)을 원장에 영속. 주간
# 회고(§13)가 만료 항목을 강제 의제로 올리고, 미처리 시 신규 트랜치 매수 정지."
#
# 두 날짜는 **파생값**이다 — 원장이 이미 갖고 있는 ``added_date`` 와 ``ExitThesis.
# review_horizon_days`` 로 완전히 결정된다. 같은 사실을 절대날짜로 한 벌 더 저장하면 편입일이
# 정정될 때 한쪽만 고쳐져 두 진실이 생긴다(원칙 F). 그래서 계약(PortfolioTarget)은 그대로 두고
# 여기서 산출하며, **주간 회고 산출물과 보유 이벤트 캘린더가 그 값을 영속**한다.
#
# 이 함수는 판정 라벨만 만든다 — 매수 정지 집행은 편입/트랜치 경로 소관이다(여기서 주문 0).

#: 편입 시 기본 재평가 시계(달력일). ``ExitThesis.review_horizon_days`` 가 있으면 그 값이 이긴다.
ACCUMULATE_REVIEW_HORIZON_DAYS = 90
#: 보유 상한 강제 재심사 시계(달력일 = 12개월). §7-2 청산 사유 ④.
ACCUMULATE_HARD_REVIEW_DAYS = 365


@dataclass(frozen=True)
class AccumulateReview:
    """ACCUMULATE 1종목의 재평가 기한 + 만료 여부(순수 파생·시계열 미판독)."""

    symbol: str
    added_date: str
    horizon_days: int
    next_review_at: str
    hard_review_at: str
    due: bool
    hard_due: bool
    days_until_review: int

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "added_date": self.added_date,
            "horizon_days": self.horizon_days,
            "next_review_at": self.next_review_at,
            "hard_review_at": self.hard_review_at,
            "due": self.due,
            "hard_due": self.hard_due,
            "days_until_review": self.days_until_review,
        }


def accumulate_review_schedule(
    targets: Iterable[Any], *, today: str
) -> tuple[AccumulateReview, ...]:
    """편입 목표 집합 → 종목별 재평가 기한 행(symbol 오름차순).

    ``targets`` = :class:`~stockbot.shared.contracts.portfolio_ledger.PortfolioTarget` 들.
    ``added_date`` 를 못 읽는 행은 **건너뛴다** — 기한을 오늘로 지어내면 매주 만료로 뜬다.
    """
    today_date = _calendar_date(today, "today")
    rows: list[AccumulateReview] = []
    for target in targets:
        added_raw = getattr(target, "added_date", None)
        symbol = getattr(target, "symbol", None)
        if not isinstance(symbol, str) or not symbol or not isinstance(added_raw, str):
            continue
        try:
            added = _calendar_date(added_raw, "target.added_date")
        except RebalanceError:
            continue
        thesis = getattr(target, "exit_thesis", None)
        horizon = getattr(thesis, "review_horizon_days", None) if thesis is not None else None
        if not isinstance(horizon, int) or isinstance(horizon, bool) or horizon <= 0:
            horizon = ACCUMULATE_REVIEW_HORIZON_DAYS
        next_review = added + timedelta(days=horizon)
        hard_review = added + timedelta(days=ACCUMULATE_HARD_REVIEW_DAYS)
        rows.append(AccumulateReview(
            symbol=symbol,
            added_date=added.isoformat(),
            horizon_days=horizon,
            next_review_at=next_review.isoformat(),
            hard_review_at=hard_review.isoformat(),
            due=today_date >= next_review,
            hard_due=today_date >= hard_review,
            days_until_review=(next_review - today_date).days,
        ))
    rows.sort(key=lambda row: row.symbol)
    return tuple(rows)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 노출 거버너 (§KP ⑦ — core 낙폭 통제. **종목 스탑이 아니다**)
# ══════════════════════════════════════════════════════════════════════════════════════
# §KP ⑦ 은 sleeve 마다 정반대 정책을 쓴다: core = 종목별 하드 스탑 **금지**(Kaminski-Lo 명제 1 —
# 준랜덤워크 + 양의 드리프트면 stopping premium 이 항상 음수 [C]) · satellite = 종목별 스탑 유지
# (모멘텀엔 stopping premium 양수, 명제 2). core 의 낙폭 통제는 그래서 **포트폴리오 층의 노출 배수**다.
#
# 두 축을 곱이 아니라 **min** 으로 합친다: 둘은 독립 사건이 아니라 같은 위험(하락 국면)을 다른 창으로
# 본 것이라 곱하면 같은 위험을 두 번 세어 과잉 축소가 된다. 더 보수적인 쪽이 그날의 배수다.

# ① Grossman-Zhou 형 drawdown control: 자본이 고점의 이 비율 아래로 내려가면 노출 0.
# ⚠️ 0.80 은 §KP ⑦ 이 명시한 값(``exposure ∝ (자본 - 0.80×고점)``)이고 [C] 로 표시된 조항이지만,
# **우리 자본·우리 변동성에 최적화된 값이 아니다**(caller-override).
GOVERNOR_EQUITY_FLOOR_FRAC = 0.80

# ② Faber 형 추세 오버레이: 지수가 10개월 이동평균 아래면 **축소**(제로 아님).
# ⚠️ 0.5 는 §KP ⑦ 원문에 없는 **관행값**이다(원문은 "축소(제로 아님)"까지만 말한다) — caller-override.
# ⚠️ 200 거래일도 근사다: 10개월 ≈ 210 거래일(월 21일)이지만 저장소 지수 캐시가 264봉 warmup 기준이라
# 200 을 쓴다. §KP 하드코딩 금지 목록 ⑤("룩백 10개월은 곡면 위 한 점")가 가리키는 바로 그 값이다.
GOVERNOR_BELOW_TREND_MULTIPLIER = 0.5
GOVERNOR_TREND_SMA_TRADING_DAYS = 200

GOVERNOR_AXIS_DRAWDOWN = "equity_drawdown"
GOVERNOR_AXIS_TREND = "index_trend"

GOVERNOR_OK = "OK"                  # 배수 1.0 = 정상 노출
GOVERNOR_REDUCED = "REDUCED"        # 0 < m < 1
GOVERNOR_SUPPRESSED = "SUPPRESSED"  # m = 0 — 신규 매수 억제


@dataclass(frozen=True)
class ExposureGovernor:
    """core **신규 매수** 노출 배수 + 그 판정 근거. 감축을 지시하지 않는다(아래 경계 참조).

    ``multiplier`` ∈ [0, 1] 은 그날 BUY 제안 금액에 곱하는 수다. 1.0 = 그대로 · 0.5 = 절반 ·
    0 = 오늘은 사지 않는다. **이미 보유한 것을 팔라는 뜻이 아니다** — 거버너 기반 보유 축소
    (sell-down)는 owner 판정(2026-08-04)으로 **기각·종결**됐다: 거버너는 매수 스로틀 전용이고,
    매도는 성과 기반 회전(사전 계획된 익절)의 몫이다(:data:`GOVERNOR_SELL_DOWN_PENDING` 참조).

    ``unknown_axes`` 가 비어 있지 않으면 **그 축은 판정에서 빠졌다**. 축이 하나라도 남아 있으면 그
    축으로만 계산한다(남은 축을 미상 때문에 버리지 않는다). 반면 **전 축 미상은 fail-closed** 라
    배수 0(신규 매수 억제)이다 — 아무것도 못 본 상태를 "사도 좋다"로 강등하면 낙폭 통제 장치가
    데이터 결손 한 번에 무력화된다. 어느 쪽이든 무엇을 못 봤는지는 이름으로 남는다.
    """

    multiplier: float
    status: str
    drawdown_multiplier: float | None = None
    trend_multiplier: float | None = None
    unknown_axes: tuple[str, ...] = ()
    equity_krw: float | None = None
    peak_equity_krw: float | None = None
    index_close: float | None = None
    index_sma: float | None = None
    reasons: tuple[str, ...] = ()

    @property
    def partial(self) -> bool:
        """판정에 못 쓴 축이 있나. True 면 이 배수는 **부분 판정**이다."""
        return bool(self.unknown_axes)

    def scale(self, notional_krw: float) -> float:
        """BUY 금액에 배수 적용(음수·비유한 입력은 계약 위반이라 fail-loud)."""
        return _non_negative(notional_krw, "notional_krw") * self.multiplier

    def to_dict(self) -> dict[str, Any]:
        return {
            "multiplier": self.multiplier,
            "status": self.status,
            "partial": self.partial,
            "drawdown_multiplier": self.drawdown_multiplier,
            "trend_multiplier": self.trend_multiplier,
            "unknown_axes": list(self.unknown_axes),
            "equity_krw": self.equity_krw,
            "peak_equity_krw": self.peak_equity_krw,
            "index_close": self.index_close,
            "index_sma": self.index_sma,
            "equity_floor_frac": GOVERNOR_EQUITY_FLOOR_FRAC,
            "below_trend_multiplier": GOVERNOR_BELOW_TREND_MULTIPLIER,
            "trend_sma_trading_days": GOVERNOR_TREND_SMA_TRADING_DAYS,
            "sell_down_pending": GOVERNOR_SELL_DOWN_PENDING,
            "reasons": list(self.reasons),
        }


# 거버너의 범위 표기: 보유 축소(sell-down)는 미구현 대기가 아니라 **owner 판정으로 기각·종결**됐다
# (2026-08-04 — "무조건적인 홀딩은 원하지 않아 … 수익좋으면 익절" = 매도는 낙폭 기계 매도가 아니라
# 성과 기반 회전[사전 계획된 익절]의 몫. strategy/plan.md §운용 철학 재정의). 이 문자열은 산출물에
# 실려 화면까지 가는 사실 서술이라, 기각 이후에도 "미구현/대기"로 읽히면 거짓이 된다 — 확정 서술로 유지.
GOVERNOR_SELL_DOWN_PENDING = (
    "노출 거버너 = 신규 매수 스로틀 전용(확정 — owner 판정 2026-08-04). 보유 축소(sell-down)는 "
    "기각됐다: 매도는 낙폭 기계 매도가 아니라 성과 기반 회전(사전 계획된 익절 — 후속 트랙)의 몫이다."
)


def _finite_or_none(value: object) -> float | None:
    """유한 양수면 그 값, 아니면 None(bool·비수치·NaN/inf·0 이하는 판정 입력이 아니다)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    out = float(value)
    return out if math.isfinite(out) else None


def exposure_governor(
    *,
    equity_krw: float | None,
    peak_equity_krw: float | None,
    index_close: float | None = None,
    index_sma: float | None = None,
    equity_floor_frac: float = GOVERNOR_EQUITY_FLOOR_FRAC,
    below_trend_multiplier: float = GOVERNOR_BELOW_TREND_MULTIPLIER,
) -> ExposureGovernor:
    """core 신규 매수 노출 배수(§KP ⑦). 순수 함수 — I/O 0 · 주문 0 · 상태 0.

    축 ①(Grossman-Zhou 형): ``m1 = clip((자본 - floor×고점) / ((1-floor)×고점), 0, 1)``.
      고점에서 1.0 → 고점 대비 20% 하락에서 0 으로 **선형** 감소한다. 자본·고점 중 하나라도 없거나
      고점이 0 이하면 이 축은 UNKNOWN(비율이 정의되지 않는다).
      ⚠️ 자본이 고점을 넘으면(신고점) 비율이 1 을 넘으므로 1.0 으로 클립한다 — 거버너는 노출을
      **키우는** 장치가 아니다(레버리지 1.0배 고정, §KP ①).

    축 ②(Faber 형): 지수 종가가 SMA 이상이면 1.0 · 아래면 ``below_trend_multiplier``(기본 0.5).
      둘 중 하나라도 없으면 UNKNOWN.

    최종 배수 = 알려진 축의 **min**(전 축 미상이면 1.0 + ``unknown_axes`` 표기).
    """
    floor = _number(equity_floor_frac, "equity_floor_frac")
    if not 0.0 <= floor < 1.0:
        raise RebalanceError(
            f"equity_floor_frac must be in [0, 1), got {equity_floor_frac!r} — 고점 대비 플로어다"
        )
    below = _number(below_trend_multiplier, "below_trend_multiplier")
    if not 0.0 <= below <= 1.0:
        raise RebalanceError(
            f"below_trend_multiplier must be in [0, 1], got {below_trend_multiplier!r}"
        )

    unknown: list[str] = []
    reasons: list[str] = []

    equity = _finite_or_none(equity_krw)
    peak = _finite_or_none(peak_equity_krw)
    if equity is None or peak is None or peak <= 0.0:
        m1 = None
        unknown.append(GOVERNOR_AXIS_DRAWDOWN)
        reasons.append(
            "자본 낙폭 축 판정 불가 — 현재 자본 또는 자본 고점을 읽지 못했다"
            f"(equity={equity_krw!r} peak={peak_equity_krw!r})."
        )
    else:
        span = (1.0 - floor) * peak
        m1 = 1.0 if span <= 0.0 else (equity - floor * peak) / span
        m1 = min(1.0, max(0.0, m1))
        if m1 < 1.0:
            reasons.append(
                f"자본 {equity:,.0f}원이 고점 {peak:,.0f}원의 {equity / peak:.1%} — "
                f"플로어 {floor:.0%} 까지 선형 축소해 배수 {m1:.3f}."
            )

    close = _finite_or_none(index_close)
    sma = _finite_or_none(index_sma)
    if close is None or sma is None or sma <= 0.0 or close <= 0.0:
        m2 = None
        unknown.append(GOVERNOR_AXIS_TREND)
        reasons.append(
            "지수 추세 축 판정 불가 — 지수 종가 또는 "
            f"{GOVERNOR_TREND_SMA_TRADING_DAYS}거래일 이동평균을 읽지 못했다"
            f"(close={index_close!r} sma={index_sma!r})."
        )
    else:
        m2 = 1.0 if close >= sma else below
        if m2 < 1.0:
            reasons.append(
                f"지수 종가 {close:,.2f} < {GOVERNOR_TREND_SMA_TRADING_DAYS}거래일 평균 "
                f"{sma:,.2f} — 추세 하회로 배수 {m2:.2f}(제로 아님)."
            )

    known = [m for m in (m1, m2) if m is not None]
    if known:
        multiplier = round(min(known), 6)
    else:
        # 🔴 **전 축 미상 = fail-closed**(적대검수 재판정). 일부 축만 미상이면 남은 축으로 판정할 수
        # 있지만, 아무 축도 못 봤는데 정상 노출로 두면 **데이터 결손이 곧 "사도 좋다"** 가 된다 —
        # 낙폭 통제 장치가 있으나 마나인 상태이며, 이 시스템의 fail-closed 규약(모르면 진행하지
        # 않는다)과도 어긋난다. 자본곡선 원장과 지수 캐시가 **둘 다** 비는 것은 정상 운영 상태가
        # 아니므로(러너가 돌면 곡선은 쌓이고 지수는 warmup 이 채운다) 그때는 사지 않는다.
        multiplier = 0.0
        reasons.append(
            "판정 가능한 축이 하나도 없다 — 자본 낙폭·지수 추세를 **둘 다** 모르는 상태에서는 신규 "
            "매수를 하지 않는다(데이터 결손을 '사도 좋다'로 강등하지 않는다). 자본곡선 원장과 지수 "
            "캐시가 채워지면 자동으로 풀린다."
        )
    if multiplier <= 0.0:
        status = GOVERNOR_SUPPRESSED
    elif multiplier < 1.0:
        status = GOVERNOR_REDUCED
    else:
        status = GOVERNOR_OK
    return ExposureGovernor(
        multiplier=multiplier,
        status=status,
        drawdown_multiplier=None if m1 is None else round(m1, 6),
        trend_multiplier=None if m2 is None else round(m2, 6),
        unknown_axes=tuple(unknown),
        equity_krw=equity,
        peak_equity_krw=peak,
        index_close=close,
        index_sma=sma,
        reasons=tuple(reasons),
    )


def trailing_average(closes: Iterable[float], window: int) -> float | None:
    """마지막 ``window`` 개 종가의 단순 평균. 표본이 모자라면 None(짧은 창으로 대체하지 않는다).

    :func:`exposure_governor` 의 ``index_sma`` 입력을 만드는 최소 primitive다 — 배선 지점(러너)이
    지수 캐시를 읽어 여기 넣는다. 창을 줄여 "그래도 평균은 냈다"고 하면 10개월 추세가 아닌 다른
    지표가 되고, 그 사실이 화면에서 사라진다(원칙 D).
    """
    if isinstance(window, bool) or not isinstance(window, int) or window <= 0:
        raise RebalanceError(f"window must be an integer > 0, got {window!r}")
    raw = list(closes)
    if len(raw) < window:
        return None
    tail = raw[-window:]
    # 🔴 창 안에 **하나라도** 비수치·NaN 이 있으면 None 이다(앞에서 걸러내고 더 먼 과거를 끌어오지
    # 않는다). 손상 봉을 조용히 빼면 평균의 기간이 달라지고(200일 평균이 아닌 다른 지표), 그것을
    # "200거래일 평균"이라 부르는 순간 화면이 거짓을 말한다 — 모르면 UNKNOWN 이 정직하다.
    values: list[float] = []
    for close in tail:
        if isinstance(close, bool) or not isinstance(close, (int, float)):
            return None
        value = float(close)
        if not math.isfinite(value):
            return None
        values.append(value)
    return round(math.fsum(values) / window, 6)


__all__ = [
    "ACCUMULATE_HARD_REVIEW_DAYS",
    "ACCUMULATE_REVIEW_HORIZON_DAYS",
    "ACTION_BUY",
    "ACTION_TRIM",
    "CORE_MONTHLY_TURNOVER_CAP_FRAC",
    "DEFAULT_MONTH_END_AVOID_TRADING_DAYS",
    "GOVERNOR_AXIS_DRAWDOWN",
    "GOVERNOR_AXIS_TREND",
    "GOVERNOR_BELOW_TREND_MULTIPLIER",
    "GOVERNOR_EQUITY_FLOOR_FRAC",
    "GOVERNOR_OK",
    "GOVERNOR_REDUCED",
    "GOVERNOR_SELL_DOWN_PENDING",
    "GOVERNOR_SUPPRESSED",
    "GOVERNOR_TREND_SMA_TRADING_DAYS",
    "MIN_PROPOSAL_NOTIONAL_KRW",
    "MONTH_END_CALENDAR_NOTE",
    "ONE_WAY_BUY_COST_PCT",
    "ONE_WAY_SELL_COST_PCT",
    "OVER_BAND_UNPROPOSED_NOTE",
    "PROPOSAL_REASONS",
    "REASON_ACCUMULATE_NOT_HELD",
    "REASON_ACCUMULATE_UNDERWEIGHT",
    "REASON_WINNER_TRIM",
    "REVIEW_ELAPSED",
    "REVIEW_FUTURE",
    "REVIEW_HORIZON_DAYS",
    "REVIEW_MOMENTUM",
    "REVIEW_NEVER",
    "REVIEW_QUALITY",
    "REVIEW_VALUE",
    "REVIEW_WITHIN",
    "SUPPRESS_BELOW_COST_THRESHOLD",
    "SUPPRESS_CASH_EXHAUSTED",
    "SUPPRESS_INCONSISTENT_ROW",
    "SUPPRESS_MONTH_END",
    "SUPPRESS_NON_TRADING_DATE",
    "SUPPRESS_REASONS",
    "SUPPRESS_REASON_TEXT",
    "SUPPRESS_TURNOVER_CAP",
    "SUPPRESS_TURNOVER_UNKNOWN",
    "TURNOVER_CAP_CAPPED",
    "TURNOVER_CAP_OK",
    "TURNOVER_CAP_UNKNOWN",
    "WINNER_TRIM_TARGET_FRAC",
    "WINNER_TRIM_TRIGGER_FRAC",
    "AccumulateReview",
    "ExposureGovernor",
    "RebalanceError",
    "RebalancePlan",
    "RebalanceProposal",
    "ReviewDue",
    "accumulate_review_schedule",
    "build_rebalance_plan",
    "exposure_governor",
    "in_month_end_window",
    "is_non_trading_day",
    "is_weekend",
    "last_weekdays_of_month",
    "monthly_turnover_from_closed_trades",
    "review_due",
    "trailing_average",
]
