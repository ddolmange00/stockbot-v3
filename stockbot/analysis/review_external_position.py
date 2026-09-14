"""Non-executable management review for positions the bot does not own.

Two lanes share ONE decision table (:func:`decide_position_review`):

* :func:`review_external_position` — a Toss-observed ``ExternalPosition`` + operator annotation,
* :func:`review_manual_position` — a hand-typed :class:`~trade.infra.manual_positions.ManualPosition`
  (평단·수량) priced from a local snapshot.

The lanes differ only in *where the numbers come from* and in one explicit policy flag
(``require_stop``), so a level rule can never drift between them.  Neither lane returns quantity,
side, or any execution instruction: the output is advice with an ``ADVISORY_ONLY`` authority.

**손절·목표는 운영자가 아니라 시스템이 산출한다** (대표님 2026-08-01: *"목표가 손절가를 왜 사용자가
입력하냐. 봇이 사용자의 평단과 수량 보고 계산해서 홀딩할지 말지 알려줘야 하는거 아니야?"*).
운영자 입력 = 평단·수량뿐이고, 무효화·익절 좌표는 :func:`suggest_position_plan` 이 시스템 자기
데이터(시나리오 큐 → 구조 레벨 → ATR)로 계산해 근거와 함께 제안하며, 그 값이 그대로 결정표 입력이
된다.  운영자가 직접 넣은 값이 있으면 그것이 권위를 이긴다(선택적 override).
"""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass, replace
from decimal import ROUND_DOWN, ROUND_HALF_UP, ROUND_UP, Decimal
from enum import StrEnum
from typing import Any

from stockbot.markets.kr.kr_tick import round_to_kr_tick  # KR 호가 격자 SSOT(사본 금지)
from stockbot.portfolio.external_position_annotations import ExternalPositionAnnotation
from stockbot.portfolio.manual_positions import ManualPosition
from stockbot.shared.contracts.external_broker_snapshot import ExternalPosition
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, InstrumentEvidence


class PositionReviewDecision(StrEnum):
    HOLD = "HOLD"
    REDUCE = "REDUCE"
    EXIT = "EXIT"
    REVIEW = "REVIEW"


@dataclass(frozen=True)
class PositionReviewCore:
    """Lane-independent result of the level/freshness decision table."""

    decision: PositionReviewDecision
    reason_codes: tuple[str, ...]
    counter_evidence: tuple[str, ...]
    r_multiple: Decimal | None


def decide_position_review(
    *,
    avg_entry: Decimal,
    current_price: Decimal | None,
    stop: Decimal | None,
    target: Decimal | None,
    blocking_reasons: Sequence[str] = (),
    counter_evidence: Sequence[str] = (),
    require_stop: bool = False,
) -> PositionReviewCore:
    """Decide HOLD / REDUCE / EXIT / REVIEW from levels alone — the single source of that table.

    ``blocking_reasons`` (stale snapshot, non-LIVE evidence, …) force ``REVIEW`` without inventing
    a direction.  ``current_price is None`` does the same: a price we do not have is never
    substituted by the entry price.  ``require_stop`` is the one lane policy: the manual lane
    refuses to say HOLD while the operator has no invalidation level, whereas the Toss lane keeps
    its pre-existing behaviour (HOLD + ``STOP_MISSING`` counter-evidence).

    ``r_multiple`` is only defined when the stop sits below the entry (a real 1R risk); otherwise it
    stays ``None`` and ``R_MULTIPLE_UNAVAILABLE`` is recorded as counter-evidence rather than a 0.

    ``TARGET_BELOW_BREAKEVEN`` (대표님 2026-08-02: *"평단이 목표가보다 위에 있어도 보유하라고"*)
    marks the one case where "레벨 안이니 HOLD" is technically true and practically useless: 익절
    목표에 도달해도 평단 아래라 **이익 실현이 아니라 손실 확정**인 구간이다.  판정 enum 은 바꾸지
    않는다 — 목표 미달이라는 사실 자체는 그대로이고, 이것은 그 사실에 빠져 있던 **다른 사실**이다
    (조언의 뉘앙스는 LLM 계층 소관이고 결정표는 사실만 정직하게 낸다).
    """
    reasons = list(blocking_reasons)
    counter = list(counter_evidence)
    if reasons:
        decision = PositionReviewDecision.REVIEW
    elif current_price is None:
        reasons.append("CURRENT_PRICE_UNAVAILABLE")
        decision = PositionReviewDecision.REVIEW
    elif require_stop and stop is None:
        reasons.append("OPERATOR_STOP_MISSING")
        decision = PositionReviewDecision.REVIEW
    elif stop is not None and current_price <= stop:
        decision = PositionReviewDecision.EXIT
        reasons.append("OPERATOR_STOP_REACHED")
        counter.append("BROKER_EXECUTION_NOT_OBSERVED")
    elif target is not None and current_price >= target:
        decision = PositionReviewDecision.REDUCE
        reasons.append("OPERATOR_TARGET_REACHED")
        counter.append("REDUCTION_SIZE_NOT_AUTHORIZED")
    else:
        decision = PositionReviewDecision.HOLD
        reasons.append("WITHIN_OPERATOR_LEVELS")
        if stop is None:
            counter.append("STOP_MISSING")
        if target is None:
            counter.append("TARGET_MISSING")
    if target is not None and avg_entry > target:
        counter.append("TARGET_BELOW_BREAKEVEN")
    risk = avg_entry - stop if stop is not None and stop < avg_entry else None
    r_multiple = (
        (current_price - avg_entry) / risk
        if current_price is not None and risk is not None and risk > 0
        else None
    )
    if r_multiple is None:
        # 손절선이 평단 이상이면 "계산 불가"가 아니라 좋은 소식이다 — 최악에 청산돼도 이익이
        # 확정되는 무위험(이익 잠금) 구간. 겁주는 라벨 대신 사실을 말한다.
        if stop is not None and stop >= avg_entry:
            counter.append("STOP_ABOVE_ENTRY_PROFIT_LOCKED")
        else:
            counter.append("R_MULTIPLE_UNAVAILABLE")
    return PositionReviewCore(
        decision=decision,
        reason_codes=tuple(reasons),
        counter_evidence=tuple(counter),
        r_multiple=r_multiple,
    )


def _text(value: Decimal | None) -> str | None:
    return None if value is None else str(value)


# ── 회복 수학 (손실 포지션이 실제로 뭘 요구하는지) ────────────────────────────────
# 대표님 2026-08-02: 평단 34,000 · 현재가 21,300 · 봇 목표 22,050 인 보유에 "보유 유지"만 나갔다.
# 목표에 도달해도 -35% 인데 그 사실이 판정 어디에도 없었다.  아래 두 함수가 그 빠진 사실을 만든다 —
# 판정(enum)을 바꾸지 않고, 판정과 **함께 나가는 수치**로.
def pnl_pct_at_price(avg_entry: Decimal, price: Decimal | None) -> Decimal | None:
    """``price`` 에 도달했을 때 평단 대비 손익률(%). 부호 그대로(손실이면 음수)."""
    if price is None or avg_entry <= 0:
        return None
    return ((price - avg_entry) / avg_entry * 100).quantize(
        Decimal("0.01"), rounding=ROUND_HALF_UP
    )


def breakeven_gain_needed_pct(
    avg_entry: Decimal, current_price: Decimal | None
) -> Decimal | None:
    """현재가에서 평단(본전)까지 필요한 상승률(%).  이미 평단 이상이면 ``None``.

    수익 구간에서 음수를 돌려주면 "필요 상승률 -5%" 같은 읽을 수 없는 값이 되므로, 회복이 필요한
    구간에서만 값을 낸다(부재의 뜻이 '미상'이 아니라 '해당 없음'이라는 것은 소비자 계약).
    """
    if current_price is None or current_price <= 0 or current_price >= avg_entry:
        return None
    return ((avg_entry - current_price) / current_price * 100).quantize(
        Decimal("0.01"), rounding=ROUND_HALF_UP
    )


# ── 손절·목표 제안 엔진 (운영자 입력 없이 시스템이 산출) ──────────────────────────────
# 우선순위: ①봇 시나리오 좌표 ②구조 레벨(지지/저항 + ATR 버퍼) ③ATR 변동성 폴백.  입력에 실재하는
# 값만 쓰고, 없으면 만들지 않는다(UNAVAILABLE + 사유).  KR 현물 롱 전용 — 숏/파생 좌표는 산출하지 않는다.
_SOURCE_SCAN = "스캔 후보 레벨"
_SOURCE_ANALYSIS = "종목 분석 지표"
_SOURCE_ATR = "ATR 변동성"

# 유효 구간: 너무 먼 레벨은 "지금 이 포지션의 손절"이 아니고(다른 국면의 레벨), 현재가에 붙은 레벨은
# 즉시-이탈 판정만 만든다.  아래 비율이 그 두 경계다.
_SUPPORT_FLOOR_RATIO = Decimal("0.85")
_SUPPORT_CEILING_RATIO = Decimal("0.998")
_RESISTANCE_FLOOR_RATIO = Decimal("1.002")
_RESISTANCE_CEILING_RATIO = Decimal("1.30")
_STOP_ATR_BUFFER = Decimal("0.4")      # 지지 아래 노이즈 버퍼(휩쏘 방지)
_ATR_STOP_MULTIPLE = Decimal("2")      # 구조 지지 부재 시 변동성 손절
_ATR_TARGET_MULTIPLE = Decimal("2.5")  # 구조 저항 부재 시 변동성 목표

# (스냅샷 필드, 한국어 근거).  순서 = 우선순위(같은 값이면 위쪽이 이긴다).  후보의 key_levels 와 분석
# technicals 는 필드명이 같아 한 표로 조회한다 — 스캔 후보 레벨이 더 넓고 최신이라 먼저 본다.
#
# ``sma20``/``sma60`` 이 표에 있는 이유: 스캔 후보는 ``ma_support``/``ma_resistance`` 로 이평 레벨을
# 이미 갖지만, 분석 technicals 에는 그 필드가 없고 이평 원값만 있다.  검색으로 들어온 비후보 종목
# (수동 보유의 대다수)이 "구조 레벨 0" 이 되어 매번 ATR 폴백으로 떨어지는 것을 막는다 — 같은 개념의
# 데이터 출처를 하나 더 연결한 것이지 새 레벨 종류를 만든 것이 아니다.
_SUPPORT_LEVELS: tuple[tuple[str, str], ...] = (
    ("swing_support", "스윙 지지"),
    ("support", "지지선"),
    ("support_zone_lo", "지지대 하단"),
    ("weekly_support", "주봉 지지"),
    ("ma_support", "이평 지지"),
    ("sma20", "20일 이평 지지"),
    ("sma60", "60일 이평 지지"),
    ("prior_low", "전일 저가"),
    ("vp_val", "VP 밸류에어리어 하단"),
)
_RESISTANCE_LEVELS: tuple[tuple[str, str], ...] = (
    ("supply_zone_lo", "매물대 하단"),   # 벽 앞 익절 — 매물대는 뚫기 전에 판다
    ("resistance", "저항선"),
    ("resistance_zone_lo", "저항대 하단"),
    ("swing_resistance", "스윙 저항"),
    ("weekly_resistance", "주봉 저항"),
    ("prior_high", "전일 고가"),
    ("vp_vah", "VP 밸류에어리어 상단"),
    ("ma_resistance", "이평 저항"),
    ("sma20", "20일 이평 저항"),
    ("sma60", "60일 이평 저항"),
)
# 손절 폭이 이 비율을 넘으면 "정상 산출"로만 두지 않고 넓다는 사실을 근거에 남긴다(0 위장 금지의
# 반대편 — 값은 그대로 주되 그 값이 뜻하는 위험을 숨기지 않는다).
_WIDE_STOP_RATIO = Decimal("0.15")

# 시나리오 큐 terminal 상태(= 채택하지 않는다).  SSOT = stockbot/scenario/scenario_queue.py ``_TERMINAL``
# 이지만 표면(dashboard)이 큐 모듈을 import 하면 안 되므로 문자열로 복제하고, 드리프트는
# tests/unit/test_manual_position_review.py 의 대조 테스트가 잡는다.
_SCENARIO_TERMINAL_STATES = frozenset({"MANAGED", "ABORTED", "EXPIRED"})
# 같은 종목에 살아있는 시나리오가 여럿이면 포지션에 가장 가까운 상태를 채택한다.
_SCENARIO_STATE_RANK: dict[str, int] = {
    "WATCH": 0, "APPROACH": 1, "RETEST_ARMED": 2, "IN_BAND": 2, "TRIGGERED": 3,
    "SUBMITTED_LEG1": 4, "SUBMITTED_LEG2": 4, "ENTERED_LEG1": 5, "ENTERED_LEG2": 5,
}


@dataclass(frozen=True)
class SuggestedPlan:
    """System-computed invalidation/target coordinates for a holding — advice, never an order.

    ``method`` 는 **손절의 출처**다(위험을 정의하는 좌표라 판정의 축).  목표는 다른 출처에서 올 수
    있고 그 사실은 ``target_source`` 에 남는다.  ``rr`` 은 평단이 아니라 **현재가 기준**이다 —
    운영자의 질문은 "지금부터 어떻게 할까"이고, 이미 지불한 평단은 남은 보상/위험의 분모가 아니다.
    """

    stop: Decimal | None
    stop_source: str | None
    stop_basis: str | None
    target: Decimal | None
    target_source: str | None
    target_basis: str | None
    method: str  # SCENARIO | STRUCTURE | ATR_FALLBACK | UNAVAILABLE
    rr: Decimal | None
    notes: tuple[str, ...]

    def to_dict(self) -> dict[str, Any]:
        return {
            "stop": _text(self.stop),
            "stop_source": self.stop_source,
            "stop_basis": self.stop_basis,
            "target": _text(self.target),
            "target_source": self.target_source,
            "target_basis": self.target_basis,
            "method": self.method,
            "rr": _text(self.rr),
            "notes": list(self.notes),
        }


def _positive_decimal(value: object) -> Decimal | None:
    """유효한 가격/지표만 Decimal 로. None/NaN/Inf/0/음수/비수치 = 사용 불가(제외, 위장 금지).

    스냅샷·큐의 좌표는 JSON float 라 ``65000.0`` 처럼 들어온다.  값이 정수면 정수 표기로 정규화해
    (수치는 동일) 화면·원장에 ``"65000.0"`` 같은 부유소수 꼬리가 새지 않게 한다.
    """
    if value is None or isinstance(value, bool):
        return None
    if isinstance(value, Decimal):
        parsed = value
    elif isinstance(value, (int, float, str)):
        try:
            parsed = Decimal(str(value).strip())
        except (ArithmeticError, ValueError):
            return None
    else:
        return None
    if not parsed.is_finite() or parsed <= 0:
        return None
    try:
        return parsed.quantize(Decimal("1")) if parsed == parsed.to_integral_value() else parsed
    except ArithmeticError:  # 표현 불가할 만큼 큰 값 — 원값 그대로(정규화는 표기 편의일 뿐)
        return parsed


def _num(value: Decimal) -> str:
    """근거 문장용 표기 — 정수면 정수로, 아니면 소수 2자리(천단위 구분)."""
    quantized = (
        value.quantize(Decimal("1"))
        if value == value.to_integral_value()
        else value.quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)
    )
    return f"{quantized:,}"


def _pct(value: Decimal) -> str:
    return f"{value.quantize(Decimal('0.01'), rounding=ROUND_HALF_UP):+}"


def _align_price(value: Decimal, *, market: str, direction: str) -> Decimal | None:
    """제안가를 유효 호가 격자로 정렬.  KR 은 KRX 호가단위 SSOT, 그 외는 소수 2자리.

    방향은 둘 다 보수 쪽이다: 손절은 내림(더 아래 = 격자 반올림 때문에 청산 조언이 앞당겨지지
    않음), 목표는 내림(벽 앞 = 익절 조언이 벽 안쪽으로 밀리지 않음).
    """
    if value <= 0:
        return None
    if market.upper() != "KR":
        rounding = ROUND_DOWN if direction == "down" else ROUND_UP
        aligned = value.quantize(Decimal("0.01"), rounding=rounding)
        return aligned if aligned > 0 else None
    aligned_won = round_to_kr_tick(float(value), direction)
    return Decimal(aligned_won) if aligned_won > 0 else None


def _level_sources(
    key_levels: Mapping[str, Any] | None, technicals: Mapping[str, Any] | None
) -> tuple[tuple[Mapping[str, Any], str], ...]:
    return tuple(
        (mapping, label)
        for mapping, label in ((key_levels, _SOURCE_SCAN), (technicals, _SOURCE_ANALYSIS))
        if isinstance(mapping, Mapping)
    )


def _nearest_level(
    price: Decimal,
    sources: tuple[tuple[Mapping[str, Any], str], ...],
    *,
    table: tuple[tuple[str, str], ...],
    low: Decimal,
    high: Decimal,
    prefer_high: bool,
) -> tuple[Decimal, str, str] | None:
    """``low``~``high`` 구간 안에서 현재가에 가장 가까운 레벨 → (값, 한국어 근거, 데이터 출처)."""
    best: tuple[Decimal, str, str] | None = None
    for key, basis in table:
        for mapping, source in sources:
            value = _positive_decimal(mapping.get(key))
            if value is None:
                continue
            if not (low <= value <= high):
                break  # 같은 필드의 하위 출처로 내려가지 않는다(우선 출처의 값이 곧 그 필드의 값)
            if best is None or (value > best[0] if prefer_high else value < best[0]):
                best = (value, basis, source)
            break
    return best


def _pick_active_scenario(
    scenarios: Sequence[Mapping[str, Any]],
) -> Mapping[str, Any] | None:
    """살아있는(terminal 아님) 시나리오 중 포지션에 가장 가까운 1건.  stop 이 없으면 후보가 아니다."""
    live = [
        row for row in scenarios
        if isinstance(row, Mapping)
        and str(row.get("state") or "").upper() not in _SCENARIO_TERMINAL_STATES
        and _positive_decimal(row.get("stop")) is not None
    ]
    if not live:
        return None
    return max(live, key=lambda row: (
        _SCENARIO_STATE_RANK.get(str(row.get("state") or "").upper(), -1),
        str(row.get("trading_date") or ""),
        str(row.get("scenario_id") or ""),
    ))


def _reward_risk(price: Decimal, stop: Decimal | None, target: Decimal | None) -> Decimal | None:
    if stop is None or target is None:
        return None
    risk = price - stop
    if risk <= 0:
        return None
    return ((target - price) / risk).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)


def suggest_position_plan(
    *,
    current_price: Decimal | None,
    avg_entry: Decimal | None = None,
    key_levels: Mapping[str, Any] | None = None,
    technicals: Mapping[str, Any] | None = None,
    scenarios: Sequence[Mapping[str, Any]] = (),
    atr: Decimal | None = None,
    market: str = "KR",
) -> SuggestedPlan:
    """평단·수량만 받은 보유 종목의 손절·목표를 시스템 데이터로 산출한다(KR 현물 롱 기준).

    산출 순서
      1. **시나리오** — 봇이 이미 계산해 큐에 올린 좌표가 살아있으면 그대로 채택한다(재계산하지
         않는다: 진입 권위와 대응 조언이 다른 좌표를 말하면 안 된다).
      2. **구조** — 현재가 아래 가장 가까운 유의미 지지 - ``0.4×ATR`` 버퍼 / 현재가 위 가장 가까운
         유의미 저항(매물대 하단 우선 = 벽 앞 익절).
      3. **ATR 폴백** — 구조 레벨이 유효 구간에 없을 때만 ``2×ATR`` 손절 / ``2.5×ATR`` 목표.

    비대칭이 하나 있고 의도적이다: 채택한 손절이 이미 현재가 위면(무효화 이탈) 그대로 두어 청산
    검토가 뜨게 하지만, 목표를 이미 넘어섰으면 다음 저항으로 **갱신**한다 — 위험은 보수적으로,
    이익은 승자를 키우는 방향(프로젝트 관리 원칙)이다.

    입력에 없는 값은 만들지 않는다.  ATR 도 지지도 없으면 ``UNAVAILABLE`` + 사유를 돌려주고, 그러면
    호출 lane 이 판정을 REVIEW 로 남긴다(추측 좌표로 HOLD 를 말하지 않는다).
    """
    notes: list[str] = []
    price = _positive_decimal(current_price)
    if price is None:
        return SuggestedPlan(
            stop=None, stop_source=None, stop_basis=None,
            target=None, target_source=None, target_basis=None,
            method="UNAVAILABLE", rr=None,
            notes=("현재가를 로컬에서 확인하지 못해 손절·목표를 산출하지 않았다.",),
        )

    sources = _level_sources(key_levels, technicals)
    atr_value = _positive_decimal(atr)
    if atr_value is None and isinstance(technicals, Mapping):
        atr_value = _positive_decimal(technicals.get("atr14"))

    stop = target = None
    stop_source = stop_basis = target_source = target_basis = None
    method = "UNAVAILABLE"

    scenario = _pick_active_scenario(scenarios)
    if scenario is not None:
        playbook = str(scenario.get("playbook") or "").strip() or "시나리오"
        stop = _positive_decimal(scenario.get("stop"))
        stop_source = f"봇 시나리오({playbook})"
        stop_basis = "시나리오 무효화 손절"
        method = "SCENARIO"
        trading_date = str(scenario.get("trading_date") or "").strip()
        notes.append(
            f"봇이 계산해 둔 {playbook} 시나리오 좌표를 채택했다"
            + (f"(거래일 {trading_date})." if trading_date else ".")
        )
        scenario_target = _positive_decimal(scenario.get("target"))
        if scenario_target is not None and scenario_target > price:
            target, target_source, target_basis = scenario_target, stop_source, "시나리오 목표"
        elif scenario_target is not None:
            notes.append(
                f"시나리오 목표 {_num(scenario_target)} 은 이미 현재가 아래 — 다음 저항으로 갱신한다."
            )

    if stop is None:
        support = _nearest_level(
            price, sources, table=_SUPPORT_LEVELS,
            low=price * _SUPPORT_FLOOR_RATIO, high=price * _SUPPORT_CEILING_RATIO,
            prefer_high=True,
        )
        if support is not None:
            anchor, basis, source = support
            buffered = anchor
            if atr_value is None:
                notes.append("ATR 미가용 — 버퍼 없이 지지 자체를 손절로 제안한다.")
            elif anchor - _STOP_ATR_BUFFER * atr_value > 0:
                buffered = anchor - _STOP_ATR_BUFFER * atr_value
            else:
                notes.append("ATR 버퍼가 지지선보다 커 버퍼 없이 지지 자체를 손절로 제안한다.")
            candidate = _align_price(buffered, market=market, direction="down")
            if candidate is not None and candidate < price:
                stop, stop_source, stop_basis, method = candidate, source, basis, "STRUCTURE"
                buffer_text = (
                    f" - 0.4×ATR({_num(atr_value)})" if buffered != anchor and atr_value else ""
                )
                notes.append(
                    f"현재가 아래 가장 가까운 {basis} {_num(anchor)}{buffer_text} = 손절 {_num(stop)}."
                )

    if stop is None and atr_value is not None:
        candidate = _align_price(
            price - _ATR_STOP_MULTIPLE * atr_value, market=market, direction="down"
        )
        if candidate is not None and candidate < price:
            stop = candidate
            stop_source, stop_basis = _SOURCE_ATR, "구조 지지 부재 — 2×ATR 변동성 기준"
            method = "ATR_FALLBACK"
            notes.append(
                f"현재가 {_num(price)} 아래 유효 구간(0.85~0.998배)에 구조 지지가 없어 "
                f"2×ATR({_num(atr_value)}) 손절을 제안한다."
            )

    if target is None:
        resistance = _nearest_level(
            price, sources, table=_RESISTANCE_LEVELS,
            low=price * _RESISTANCE_FLOOR_RATIO, high=price * _RESISTANCE_CEILING_RATIO,
            prefer_high=False,
        )
        if resistance is not None:
            anchor, basis, source = resistance
            candidate = _align_price(anchor, market=market, direction="down")
            if candidate is not None and candidate > price:
                target, target_source, target_basis = candidate, source, basis
                notes.append(f"현재가 위 가장 가까운 {basis} {_num(anchor)} 앞을 목표로 제안한다.")

    if target is None and atr_value is not None:
        candidate = _align_price(
            price + _ATR_TARGET_MULTIPLE * atr_value, market=market, direction="down"
        )
        provisional = _reward_risk(price, stop, candidate) if candidate is not None else None
        if candidate is not None and candidate > price and (provisional is None or provisional >= 1):
            target = candidate
            target_source, target_basis = _SOURCE_ATR, "구조 저항 부재 — 2.5×ATR 변동성 기준"
            notes.append(
                f"현재가 위 유효 구간(1.002~1.30배)에 구조 저항이 없어 "
                f"2.5×ATR({_num(atr_value)}) 목표를 제안한다."
            )
        elif provisional is not None:
            notes.append(
                f"2.5×ATR 목표는 손절 대비 RR {provisional} — 1 미만이라 목표를 제안하지 않는다."
            )

    rr = _reward_risk(price, stop, target)
    if rr is not None and rr < 1:
        notes.append(f"RR {rr} — 목표까지 여유가 손절 위험보다 작다(익절 우선 검토).")
    if stop is None:
        notes.append("기술 데이터 부족 — [분석] 실행 필요(유효 구간 지지·ATR 모두 없음).")
    elif price <= stop:
        notes.append(f"현재가 {_num(price)} 가 제안 손절 {_num(stop)} 아래 — 무효화 구간이다.")
    elif (price - stop) / price > _WIDE_STOP_RATIO:
        notes.append(
            f"손절 폭이 현재가 대비 {_pct((stop - price) / price * 100)}% 로 넓다 — 변동성이 크거나 "
            f"구조 레벨이 없어서다([분석] 재실행으로 레벨을 확보하면 좁혀진다)."
        )

    entry = _positive_decimal(avg_entry)
    if stop is not None and entry is not None:
        gap = (stop - entry) / entry * 100
        notes.append(
            f"제안 손절이 평단 {_num(entry)} 위 — 손실 없이 방어하는 구간이다({_pct(gap)}%)."
            if stop >= entry
            else f"손절 도달 시 평단 {_num(entry)} 대비 {_pct(gap)}% 손실이 확정된다."
        )

    return SuggestedPlan(
        stop=stop, stop_source=stop_source, stop_basis=stop_basis,
        target=target, target_source=target_source, target_basis=target_basis,
        method=method, rr=rr, notes=tuple(notes),
    )


def read_trend_context(technicals: Mapping[str, Any] | None) -> dict[str, Any]:
    """추세·과열 컨텍스트 한 줄 요약.  분석 technicals 에 실재하는 값만 읽는다(없으면 None 유지)."""
    context: dict[str, Any] = {
        "trend_label": None, "ma_state": None, "rsi14": None, "rsi_label": None,
        "price_vs_ma20_pct": None, "as_of": None, "blank_reason": None,
    }
    if not isinstance(technicals, Mapping):
        context["blank_reason"] = "종목 분석 지표 없음 — [분석]을 실행하면 추세가 계산된다."
        return context
    as_of = technicals.get("as_of")
    context["as_of"] = as_of if isinstance(as_of, str) else None

    rsi = _positive_decimal(technicals.get("rsi14"))
    if rsi is not None:
        context["rsi14"] = str(rsi.quantize(Decimal("0.1"), rounding=ROUND_HALF_UP))
        context["rsi_label"] = "과열" if rsi > 70 else ("과매도" if rsi < 30 else "중립")

    price = _positive_decimal(technicals.get("price"))
    sma20 = _positive_decimal(technicals.get("sma20"))
    sma60 = _positive_decimal(technicals.get("sma60"))
    if price is None or (sma20 is None and sma60 is None):
        context["blank_reason"] = "이평(20·60일) 미산출 — 봉 수가 부족하거나 분석이 오래됐다."
        return context
    if sma20 is not None:
        context["price_vs_ma20_pct"] = str(
            ((price - sma20) / sma20 * 100).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)
        )
    if sma20 is None or sma60 is None:
        single = sma20 or sma60
        label = "20일선" if sma20 is not None else "60일선"
        above = price > single
        context["ma_state"] = "SHORT_ONLY_UP" if above else "SHORT_ONLY_DOWN"
        context["trend_label"] = f"{label} {'위' if above else '아래'} — {'단기 상승' if above else '단기 하락'}"
        return context
    if price > sma20 and price > sma60:
        aligned = sma20 > sma60
        context["ma_state"] = "UPTREND_ALIGNED" if aligned else "ABOVE_MA_MIXED"
        context["trend_label"] = (
            "20·60일선 위 정배열 — 상승 추세" if aligned
            else "20·60일선 위이나 이평 역배열 — 추세 전환 시도"
        )
    elif price > sma60:
        context["ma_state"] = "PULLBACK"
        context["trend_label"] = "20일선 아래·60일선 위 — 조정 구간"
    elif price > sma20:
        context["ma_state"] = "REBOUND_ATTEMPT"
        context["trend_label"] = "20일선 위·60일선 아래 — 반등 시도"
    else:
        context["ma_state"] = "DOWNTREND"
        context["trend_label"] = "주요 이평 아래 — 하락 추세"
    return context


@dataclass(frozen=True)
class PositionReview:
    position_id: str
    symbol: str
    decision: PositionReviewDecision
    execution_authority: str
    annotation_status: str
    stale_gate: str
    evidence_set_id: str
    reason_codes: tuple[str, ...]
    counter_evidence: tuple[str, ...]
    stop: Decimal | None
    target: Decimal | None
    r_multiple: Decimal | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "position_id": self.position_id,
            "symbol": self.symbol,
            "decision": self.decision.value,
            "execution_authority": self.execution_authority,
            "annotation_status": self.annotation_status,
            "stale_gate": self.stale_gate,
            "evidence_set_id": self.evidence_set_id,
            "reason_codes": list(self.reason_codes),
            "counter_evidence": list(self.counter_evidence),
            "stop": None if self.stop is None else str(self.stop),
            "target": None if self.target is None else str(self.target),
            "r_multiple": None if self.r_multiple is None else str(self.r_multiple),
        }


def review_external_position(
    position: ExternalPosition,
    *,
    annotation: ExternalPositionAnnotation | None,
    evidence: InstrumentEvidence,
    snapshot_status: str,
) -> PositionReview:
    """Return advice only; no quantity, order side, or execution instruction exists."""
    if evidence.symbol != position.symbol or evidence.market != position.market:
        raise ValueError("instrument evidence symbol/market does not match position")
    if annotation is not None and (
        annotation.position_id != position.position_id or annotation.symbol != position.symbol
    ):
        raise ValueError("annotation position_id/symbol does not match position")

    freshness: list[str] = []
    evidence_live = all(section.health is EvidenceHealth.LIVE for section in evidence.sections)
    if snapshot_status != "LIVE":
        freshness.append("POSITION_SNAPSHOT_STALE")
    if not evidence_live:
        freshness.append("INSTRUMENT_EVIDENCE_NOT_LIVE")
    stale_gate = "OPEN" if not freshness else "BLOCKED"

    if annotation is None:
        # 귀속 자체가 없으면 레벨 판정에 들어갈 입력이 없다 — 좌표를 지어내지 않고 REVIEW 로 끝낸다.
        reasons = [*freshness, "ANNOTATION_MISSING"]
        counter: list[str] = []
        decision = PositionReviewDecision.REVIEW
        stop = target = r_multiple = None
        annotation_status = "UNATTRIBUTED"
    else:
        annotation_status = "ATTRIBUTED"
        stop = annotation.stop
        target = annotation.target
        core = decide_position_review(
            avg_entry=position.actual_avg_entry,
            current_price=position.current_price,
            stop=stop,
            target=target,
            blocking_reasons=freshness,
        )
        decision = core.decision
        reasons = list(core.reason_codes)
        counter = list(core.counter_evidence)
        r_multiple = core.r_multiple

    return PositionReview(
        position_id=position.position_id,
        symbol=position.symbol,
        decision=decision,
        execution_authority="ADVISORY_ONLY",
        annotation_status=annotation_status,
        stale_gate=stale_gate,
        evidence_set_id=evidence.evidence_set_id,
        reason_codes=tuple(reasons),
        counter_evidence=tuple(counter),
        stop=stop,
        target=target,
        r_multiple=r_multiple,
    )


@dataclass(frozen=True)
class ManualPositionReview:
    """Advice for a hand-entered holding.  Carries the price it judged and that price's origin.

    ``stop`` / ``target`` 은 **판정에 실제로 쓰인(effective)** 좌표다.  그 좌표가 어디서 왔는지는
    ``stop_authority`` / ``target_authority`` (``OPERATOR`` = 운영자 직접 지정 · ``SYSTEM`` = 제안
    엔진 산출 · ``NONE`` = 산출 실패)와 ``plan`` 의 출처·근거가 말한다.

    ``breakeven_gain_needed_pct`` / ``pnl_at_target_pct`` = 회복 수학(:func:`breakeven_gain_needed_pct`
    · :func:`pnl_pct_at_price`).  "목표에 도달해도 얼마나 잃는가"를 판정과 같은 payload 에 실어,
    HOLD 라는 한 단어가 그 손실을 덮지 못하게 한다.
    """

    symbol: str
    market: str
    ownership: str
    execution_authority: str
    decision: PositionReviewDecision
    reason_codes: tuple[str, ...]
    counter_evidence: tuple[str, ...]
    avg_entry: Decimal
    quantity: Decimal
    current_price: Decimal | None
    price_as_of: str | None
    price_source: str | None
    price_stale: bool
    stop: Decimal | None
    target: Decimal | None
    stop_authority: str
    target_authority: str
    r_multiple: Decimal | None
    unrealized_pnl: Decimal | None
    unrealized_return_pct: Decimal | None
    breakeven_gain_needed_pct: Decimal | None
    pnl_at_target_pct: Decimal | None
    plan: SuggestedPlan
    trend: dict[str, Any]

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "market": self.market,
            "ownership": self.ownership,
            "execution_authority": self.execution_authority,
            "decision": self.decision.value,
            "reason_codes": list(self.reason_codes),
            "counter_evidence": list(self.counter_evidence),
            "avg_entry": str(self.avg_entry),
            "quantity": str(self.quantity),
            "current_price": _text(self.current_price),
            "price_as_of": self.price_as_of,
            "price_source": self.price_source,
            "price_stale": self.price_stale,
            "stop": _text(self.stop),
            "target": _text(self.target),
            "stop_authority": self.stop_authority,
            "target_authority": self.target_authority,
            "r_multiple": _text(self.r_multiple),
            "unrealized_pnl": _text(self.unrealized_pnl),
            "unrealized_return_pct": _text(self.unrealized_return_pct),
            "breakeven_gain_needed_pct": _text(self.breakeven_gain_needed_pct),
            "pnl_at_target_pct": _text(self.pnl_at_target_pct),
            "plan": self.plan.to_dict(),
            "trend": self.trend,
        }


def review_manual_position(
    position: ManualPosition,
    *,
    current_price: Decimal | None,
    price_as_of: str | None = None,
    price_source: str | None = None,
    price_stale: bool = False,
    key_levels: Mapping[str, Any] | None = None,
    technicals: Mapping[str, Any] | None = None,
    scenarios: Sequence[Mapping[str, Any]] = (),
) -> ManualPositionReview:
    """Review a hand-typed holding (평단·수량) against **system-computed** levels (advice only).

    좌표 해석 순서 = ①운영자가 직접 지정한 값(있으면 그것이 권위) ②:func:`suggest_position_plan` 이
    산출한 제안값.  손절·목표는 각각 독립으로 해석되므로 "손절만 직접 지정 + 목표는 제안"이 가능하다.

    Lane differences from :func:`review_external_position`, both deliberate:

    * ``require_stop=True`` — without an invalidation level there is no risk unit and no
      defensible HOLD, so the decision is ``REVIEW`` with ``OPERATOR_STOP_MISSING``.  제안 엔진이
      산출에 성공하면 그 손절이 들어가므로 이 경로는 "레벨도 ATR 도 없는" 진짜 데이터 부족일 때만
      남는다(운영자에게 손절 입력을 떠넘기지 않는다).
    * a stale local price does **not** block the judgement (the operator asked what to do with the
      last price we actually have); it is surfaced as ``PRICE_STALE`` counter-evidence plus the
      ``price_as_of`` / ``price_source`` receipt, so the advice is never read as live.

    ``quantity`` is used only to size the unrealized P&L shown back to the operator — nothing here
    produces an order quantity.
    """
    plan = suggest_position_plan(
        current_price=current_price,
        avg_entry=position.avg_entry,
        key_levels=key_levels,
        technicals=technicals,
        scenarios=scenarios,
        market=position.market,
    )
    stop = position.stop if position.stop is not None else plan.stop
    target = position.target if position.target is not None else plan.target
    overrides: list[str] = []
    if position.stop is not None:
        overrides.append(
            f"손절 직접 지정 {_num(position.stop)} — 제안값"
            + (f" {_num(plan.stop)}" if plan.stop is not None else " 없음")
            + " 대신 입력값으로 판정했다."
        )
    if position.target is not None:
        overrides.append(
            f"목표 직접 지정 {_num(position.target)} — 제안값"
            + (f" {_num(plan.target)}" if plan.target is not None else " 없음")
            + " 대신 입력값으로 판정했다."
        )
    if overrides:
        plan = replace(plan, notes=(*plan.notes, *overrides))

    core = decide_position_review(
        avg_entry=position.avg_entry,
        current_price=current_price,
        stop=stop,
        target=target,
        counter_evidence=("PRICE_STALE",) if price_stale and current_price is not None else (),
        require_stop=True,
    )
    move = None if current_price is None else current_price - position.avg_entry
    return ManualPositionReview(
        symbol=position.symbol,
        market=position.market,
        ownership="MANUAL_LOCAL",
        execution_authority="ADVISORY_ONLY",
        decision=core.decision,
        reason_codes=core.reason_codes,
        counter_evidence=core.counter_evidence,
        avg_entry=position.avg_entry,
        quantity=position.quantity,
        current_price=current_price,
        price_as_of=price_as_of,
        price_source=price_source,
        price_stale=price_stale,
        stop=stop,
        target=target,
        stop_authority=_authority(position.stop, stop),
        target_authority=_authority(position.target, target),
        r_multiple=core.r_multiple,
        unrealized_pnl=None if move is None else move * position.quantity,
        unrealized_return_pct=(
            None if move is None
            else (move / position.avg_entry * 100).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)
        ),
        breakeven_gain_needed_pct=breakeven_gain_needed_pct(position.avg_entry, current_price),
        pnl_at_target_pct=pnl_pct_at_price(position.avg_entry, target),
        plan=plan,
        trend=read_trend_context(technicals),
    )


def _authority(operator_value: Decimal | None, effective: Decimal | None) -> str:
    if operator_value is not None:
        return "OPERATOR"
    return "SYSTEM" if effective is not None else "NONE"
