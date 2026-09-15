"""포지션 이벤트 사유 어휘(STR-19) — typed code + 한국어 템플릿 + 차트 마커. 순수·LLM 0.

대표님 2026-09-15: *"모든 포지션관리 이벤트는 그 사유가 기록되어야 해 (…) 이벤트 id 에 근거를
자연어로 매칭시켜 대시보드에 보이도록. **LLM 이 아니라 코드로** 구현해 대시보드에 데이터만
넘겨주면 페이지에서 그대로 해석."*

설계 계약:
  - **원장에는 코드와 숫자만**: 생산자는 ``reason_code``(이 enum 값) + ``reason_facts``(숫자 dict)를
    이벤트 payload 에 각인한다. 자연어 문장은 **저장하지 않는다** — 소비 시 :func:`render_reason`
    이 만든다. 그래야 어휘를 고치면 과거 원장도 새 문장으로 읽힌다(원장 재작성 0).
  - **발명 금지**: 이 목록의 모든 코드는 현행 코드에 **실제 생산 지점이 있다**(아래 각 spec 의
    ``producer``). 계획만 있고 생산자가 없는 사유는 넣지 않는다(원칙 A).
  - **날조 금지**: 템플릿 자리표시자에 사실이 없으면 ``—`` 로 렌더한다. 추정값을 채우지 않는다.
  - **순수**: 이 모듈은 I/O·시계·난수·LLM 을 쓰지 않는다. 같은 입력 = 같은 문장.

소비자: ``stockbot/surface/dashboard/shadow_perf_reader.py`` ·
``stockbot/surface/dashboard/us_shadow_perf_reader.py`` → ``templates/desk.html``
(목록 문장 + 차트 마커). 표면은 문장을 만들지 않고 받은 문장을 그대로 놓는다.
"""

from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from enum import StrEnum

from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

#: 사실이 없을 때 자리표시자에 들어가는 문자(날조 금지 — 0 으로 강등하지 않는다).
MISSING_FACT = "—"


class ReasonCategory(StrEnum):
    """사유 계열 — 화면 그룹핑·필터 축."""

    ENTRY = "ENTRY"    # 신규 진입(첫 leg)
    ADD = "ADD"        # 보유 중 수량 증가(사다리 2/3차·불타기)
    EXIT = "EXIT"      # 청산(부분·전량)
    STOP = "STOP"      # 스톱 이동(체결 없음)


class ChartMarker(StrEnum):
    """차트/목록 마커 토큰. 값 = 표면이 그대로 쓰는 기호(색은 category 가 정한다)."""

    BUY = "BUY"              # ▲ 매수 체결
    ADD = "ADD"              # ⬆ 증량 체결
    SELL = "SELL"            # ▼ 매도 체결
    STOP_MOVE = "STOP_MOVE"  # ◆ 스톱 이동


class EventReason(StrEnum):
    """이벤트 사유 코드. 값 = 원장 각인 문자열(변경 시 과거 원장이 미상이 되므로 추가만 한다)."""

    # ── ENTRY ────────────────────────────────────────────────────────────────
    ENTRY_IMMEDIATE = "ENTRY_IMMEDIATE"
    ENTRY_PULLBACK_LIMIT = "ENTRY_PULLBACK_LIMIT"
    STARTER_TRANCHE = "STARTER_TRANCHE"
    LADDER_LEG1_TOUCH = "LADDER_LEG1_TOUCH"
    # ── ADD ──────────────────────────────────────────────────────────────────
    LADDER_LEG_PLANNED = "LADDER_LEG_PLANNED"
    LADDER_LEG_EARLY_RVOL = "LADDER_LEG_EARLY_RVOL"
    PENDING_LEG_REFILL = "PENDING_LEG_REFILL"
    PYRAMID_ADD_NEW_HIGH = "PYRAMID_ADD_NEW_HIGH"
    PYRAMID_ADD_CATALYST = "PYRAMID_ADD_CATALYST"
    # ── EXIT ─────────────────────────────────────────────────────────────────
    STOP_HIT_PROTECTIVE = "STOP_HIT_PROTECTIVE"
    STOP_HIT_BREAKEVEN = "STOP_HIT_BREAKEVEN"
    STOP_HIT_TRAILING = "STOP_HIT_TRAILING"
    TAKE_PROFIT_TP1 = "TAKE_PROFIT_TP1"
    TAKE_PROFIT_TP2 = "TAKE_PROFIT_TP2"
    TAKE_PROFIT_TARGET = "TAKE_PROFIT_TARGET"
    PARTIAL_RISK_CUT = "PARTIAL_RISK_CUT"
    GIVEBACK = "GIVEBACK"
    REVERSE_SIGNAL = "REVERSE_SIGNAL"
    TIME_STOP = "TIME_STOP"
    HOLDING_LIMIT = "HOLDING_LIMIT"
    SIGNAL_INVALIDATION = "SIGNAL_INVALIDATION"
    ANTICIPATORY_STOP = "ANTICIPATORY_STOP"
    CLOSE_CONFIRM_BREAK = "CLOSE_CONFIRM_BREAK"
    NEWS_INVALIDATION = "NEWS_INVALIDATION"
    RISK_GOVERNOR_FLATTEN = "RISK_GOVERNOR_FLATTEN"
    NAV_BASIS_MIGRATION = "NAV_BASIS_MIGRATION"
    STALE_FORCED_EXIT = "STALE_FORCED_EXIT"
    MANUAL_OVERRIDE = "MANUAL_OVERRIDE"
    UNKNOWN_RECONCILED_EXIT = "UNKNOWN_RECONCILED_EXIT"
    EVICTED_NO_STRATEGY = "EVICTED_NO_STRATEGY"
    SESSION_FORCED_FLAT = "SESSION_FORCED_FLAT"
    # ── STOP(이동) ───────────────────────────────────────────────────────────
    STOP_ARMED_BREAKEVEN = "STOP_ARMED_BREAKEVEN"
    STOP_RAISED_TRAIL = "STOP_RAISED_TRAIL"
    STOP_RAISED_STRUCTURE = "STOP_RAISED_STRUCTURE"
    STOP_RAISED_PYRAMID = "STOP_RAISED_PYRAMID"
    STOP_RAISED_TP1_BREAKEVEN = "STOP_RAISED_TP1_BREAKEVEN"
    STOP_RAISED_TP2_TRAIL = "STOP_RAISED_TP2_TRAIL"
    # HOLD 계열 어휘는 두지 않는다: 원장에 남는 것은 **체결·스톱 이동 이벤트**뿐이고
    # (``STOP_MOVED`` 는 new_stop > prev_stop 일 때만 emit), 무행동 HOLD·재시나리오는
    # 어떤 이벤트도 만들지 않는다 — 생산자 없는 코드를 어휘에 두면 "있는 사유"로 읽힌다.


@dataclass(frozen=True)
class ReasonSpec:
    """한 사유의 계약: 계열 · 마커 · 한국어 템플릿 · 생산 지점(파일 실명).

    ``template`` 의 ``{placeholder}`` 는 ``reason_facts`` 키다. 사실이 없으면
    :data:`MISSING_FACT` 로 렌더한다(추정 금지).
    """

    code: EventReason
    category: ReasonCategory
    marker: ChartMarker
    template: str
    producer: str


def _spec(
    code: EventReason,
    category: ReasonCategory,
    marker: ChartMarker,
    template: str,
    producer: str,
) -> tuple[EventReason, ReasonSpec]:
    return code, ReasonSpec(code, category, marker, template, producer)


#: 사유 → 계약. ``producer`` 는 이 사유를 실제로 내는 코드 위치(실명 — 없는 지점 금지).
REASON_SPECS: dict[EventReason, ReasonSpec] = dict(
    (
        _spec(
            EventReason.ENTRY_IMMEDIATE,
            ReasonCategory.ENTRY,
            ChartMarker.BUY,
            "시나리오 트리거가 도달해 즉시 진입했습니다 — {qty}주 @ {price} · 계획 스톱 {stop}.",
            "stockbot/app/runtime/shadow_lifecycle.py::consider_entry → _open",
        ),
        _spec(
            EventReason.ENTRY_PULLBACK_LIMIT,
            ReasonCategory.ENTRY,
            ChartMarker.BUY,
            "걸어둔 눌림 지정가 {trigger} 에 가격이 닿아 진입했습니다 — {qty}주 @ {price}"
            " · 계획 스톱 {stop}.",
            "stockbot/app/runtime/shadow_lifecycle.py::_consider_pending_limit → _open",
        ),
        _spec(
            EventReason.STARTER_TRANCHE,
            ReasonCategory.ENTRY,
            ChartMarker.BUY,
            "스타터(계획 1R 의 1차 트랜치) — 자리가 오기 전에 {qty}주 @ {price} 로 먼저 담갔습니다"
            " · 잔여는 하위 구조 레벨에 사다리로 예약.",
            "stockbot/app/runtime/shadow_lifecycle.py::consider_loose_plan_entry"
            " → _finalize_ladder_plan(first_is_immediate=True) → _open",
        ),
        _spec(
            EventReason.LADDER_LEG1_TOUCH,
            ReasonCategory.ENTRY,
            ChartMarker.BUY,
            "사다리 1차 계획가 {trigger} 도달 — {qty}주 @ {price} 진입 · 전 트랜치 단일 계획 스톱"
            " {stop}.",
            "stockbot/app/runtime/shadow_lifecycle.py::_fill_leg → _open",
        ),
        _spec(
            EventReason.LADDER_LEG_PLANNED,
            ReasonCategory.ADD,
            ChartMarker.ADD,
            "사전 계획된 {leg}차 진입 — 눌림이 계획 레벨 {trigger} 에 도달해 {qty}주 @ {price} 체결"
            " · 총 리스크는 계획 1R 안(단일 계획 스톱 {stop}).",
            "stockbot/app/runtime/shadow_lifecycle.py::_rebuild_position_on_leg(early=False)",
        ),
        _spec(
            EventReason.LADDER_LEG_EARLY_RVOL,
            ReasonCategory.ADD,
            ChartMarker.ADD,
            "{leg}차 진입 앞당김 — 지지 존 침투 후 2연속 반등 ∧ RVOL {rvol}(하한 {rvol_min}) 확인,"
            " 계획가 {trigger} 를 기다리지 않고 관측가 {price} 에 {qty}주 체결"
            " · leg 리스크 예산 안에서 수량 축소.",
            "stockbot/app/runtime/shadow_lifecycle.py::_fill_leg_early"
            " → _rebuild_position_on_leg(early=True)",
        ),
        _spec(
            EventReason.PENDING_LEG_REFILL,
            ReasonCategory.ADD,
            ChartMarker.ADD,
            "직전 틱에 호가 잔량이 모자라 남았던 지정가 잔여분이 체결됐습니다 — {qty}주 @ {price}.",
            "stockbot/app/runtime/shadow_lifecycle.py::_rebuild_position_on_pending_fill",
        ),
        _spec(
            EventReason.PYRAMID_ADD_NEW_HIGH,
            ReasonCategory.ADD,
            ChartMarker.ADD,
            "불타기 — 신고가 갱신 ∧ 최대유리이탈 {mfe_r}R(무장 {arm_r}R) 로 추세가 확인돼"
            " {qty}주 @ {price} 증량, 스톱을 {new_stop} 로 올려 총손실을 최초 1R 안에 고정.",
            "stockbot/position/position_manager.py::_maybe_pyramid"
            " → stockbot/app/runtime/shadow_lifecycle.py::_apply_pyramid_add",
        ),
        _spec(
            EventReason.PYRAMID_ADD_CATALYST,
            ReasonCategory.ADD,
            ChartMarker.ADD,
            "불타기(촉매 동반) — 신고가 갱신 ∧ 최대유리이탈 {mfe_r}R 에 더해 호재 공시 severity"
            " {catalyst_severity} 가 관측돼 {qty}주 @ {price} 증량, 스톱 {new_stop} 로 총 1R 고정.",
            "stockbot/app/runtime/shadow_lifecycle.py::_apply_pyramid_add(catalyst_severity>0)",
        ),
        _spec(
            EventReason.STOP_HIT_PROTECTIVE,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "최초 보호 스톱 {stop} 이탈 — 계획대로 {qty}주 @ {price} 전량 손절(계획 1R 손실).",
            "stockbot/position/position_manager.py(reason=stop_hit)"
            " → stockbot/learning/exit_attribution/exit_reason_map.py",
        ),
        _spec(
            EventReason.STOP_HIT_BREAKEVEN,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "본전으로 올려둔 스톱 {stop} 에 닿아 청산 — {qty}주 @ {price}(손실 없이 회수).",
            "stockbot/learning/exit_attribution/exit_reason_map.py(BREAKEVEN_STOP_HIT)",
        ),
        _spec(
            EventReason.STOP_HIT_TRAILING,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "따라 올린 트레일 스톱 {stop} 에 닿아 청산 — {qty}주 @ {price}.",
            "stockbot/learning/exit_attribution/exit_reason_map.py(TRAILING_STOP_HIT)",
        ),
        _spec(
            EventReason.TAKE_PROFIT_TP1,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "1차 목표 도달 — {qty}주 @ {price} 부분 익절하고 스톱을 본전 {new_stop} 로 올렸습니다.",
            "stockbot/position/position_manager.py(reason=tp1_partial_breakeven_stop)",
        ),
        _spec(
            EventReason.TAKE_PROFIT_TP2,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "2차 목표 도달 — {qty}주 @ {price} 익절하고 잔량은 트레일 스톱 {new_stop} 로 넘겼습니다.",
            "stockbot/position/position_manager.py(reason=tp2_partial_start_trail)",
        ),
        _spec(
            EventReason.TAKE_PROFIT_TARGET,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "계획 목표가 도달 — {qty}주 @ {price} 청산.",
            "stockbot/execution/us_shadow_book.py::_close(ExitReason.TAKE_PROFIT·tier FINAL)",
        ),
        _spec(
            EventReason.PARTIAL_RISK_CUT,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "손실이 계획 R 의 {penetration_r} 만큼 침투해 잔량 일부({qty}주 @ {price})를 덜어"
            " 리스크 예산을 줄였습니다(스톱은 그대로).",
            "stockbot/position/position_manager.py(reason=partial_risk_cut)",
        ),
        _spec(
            EventReason.GIVEBACK,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "최대유리이탈 {mfe_r}R 을 찍은 뒤 고점 대비 {giveback_frac} 를 반납해(임계 {threshold})"
            " 이익을 지키려 {qty}주 @ {price} 전량 청산.",
            "stockbot/position/position_manager.py(reason=giveback)",
        ),
        _spec(
            EventReason.REVERSE_SIGNAL,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "역신호 — 구조 이탈 ∧ 다축 판정이 EXIT 로 기울어(최대유리이탈 {mfe_r}R 로 승자도 아님)"
            " {qty}주 @ {price} 청산.",
            "stockbot/position/position_manager.py(reason=reverse_signal)",
        ),
        _spec(
            EventReason.TIME_STOP,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "{bars_held}봉 동안 정체하고 최대유리이탈이 {mfe_r}R(하한 {min_mfe_r}R)에 그쳐"
            " 죽은 자리로 판정, {qty}주 @ {price} 청산.",
            "stockbot/position/position_manager.py(reason=time_stop)",
        ),
        _spec(
            EventReason.HOLDING_LIMIT,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "보유 {trading_days_held}거래일로 스윙 지평 상한 {limit_trading_days}일을 넘겨"
            " {qty}주 @ {price} 청산(장투 승격 조건 미충족).",
            "stockbot/position/position_manager.py(reason=holding_limit)",
        ),
        _spec(
            EventReason.SIGNAL_INVALIDATION,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "진입 논지가 무효화돼 {qty}주 @ {price} 청산.",
            "stockbot/shared/contracts/trade_journal.py::ExitReason.SIGNAL_INVALIDATION"
            " (구 원장 판독 · governor 경로)",
        ),
        _spec(
            EventReason.ANTICIPATORY_STOP,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "구조 레벨이 연속 이탈해 스톱 도달 전에 선제 청산 — {qty}주 @ {price}.",
            "stockbot/app/runtime/shadow_lifecycle.py::consider_anticipatory_key"
            " → _force_full_exit(ANTICIPATORY_STOP)",
        ),
        _spec(
            EventReason.CLOSE_CONFIRM_BREAK,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "종가가 구조 하단 아래로 확정 이탈해 {qty}주 @ {price} 전량 청산.",
            "stockbot/app/runtime/shadow_lifecycle.py::consider_close_confirm_break"
            " → _force_full_exit(CLOSE_CONFIRM_BREAK)",
        ),
        _spec(
            EventReason.NEWS_INVALIDATION,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "악재 공시가 떠 보유 논지가 깨져 {qty}주 @ {price} 즉시 전량 청산.",
            "stockbot/app/runtime/shadow_lifecycle.py::consider_news_invalidation"
            " → _force_full_exit(NEWS_INVALIDATION)",
        ),
        _spec(
            EventReason.RISK_GOVERNOR_FLATTEN,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "리스크 거버너(킬스위치·일손실·총노출·낙폭)가 발동해 {qty}주 @ {price} 강제 청산 —"
            " 셋업 판단이 아니라 계좌 보호입니다.",
            "stockbot/shared/contracts/trade_journal.py::ExitReason.RISK_GOVERNOR_FLATTEN",
        ),
        _spec(
            EventReason.NAV_BASIS_MIGRATION,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "자본 기준이 {from_basis} → {to_basis} 로 전환돼, 구 기준으로 사이징된 보유"
            "(전환 시점 총 노출 {legacy_gross_usd} USD)를 정리 청산했습니다 —"
            " {qty}주 @ {price}. 셋업 판단이 아니라 회계 기준 전환입니다.",
            "stockbot/execution/us_shadow_book.py::flatten_nav_basis",
        ),
        _spec(
            EventReason.STALE_FORCED_EXIT,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "가격 피드가 끊긴 채 스톱 근처에 머물러 보호 목적으로 {qty}주 @ {price} 청산했습니다.",
            "stockbot/app/runtime/shadow_lifecycle.py::consider_stale_key"
            " · stockbot/app/runtime/order_loop.py::_stale_protection",
        ),
        _spec(
            EventReason.MANUAL_OVERRIDE,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "사람이 직접 청산했습니다 — {qty}주 @ {price}(모델 성과 코호트에서 제외).",
            "stockbot/shared/contracts/trade_journal.py::ExitReason.MANUAL_OVERRIDE",
        ),
        _spec(
            EventReason.UNKNOWN_RECONCILED_EXIT,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "청산은 확인됐지만 사유를 원장에서 특정하지 못했습니다 — {qty}주 @ {price}(미상).",
            "stockbot/learning/exit_attribution/exit_reason_map.py(미매핑 fallthrough)",
        ),
        _spec(
            EventReason.EVICTED_NO_STRATEGY,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "관리 전략이 붙어 있지 않은 유령 leg 이라 정리 청산했습니다 — {qty}주 @ {price}.",
            "stockbot/shared/contracts/trade_journal.py::ExitReason.EVICTED_NO_STRATEGY",
        ),
        _spec(
            EventReason.SESSION_FORCED_FLAT,
            ReasonCategory.EXIT,
            ChartMarker.SELL,
            "장 마감 강제청산(구 정책) — {qty}주 @ {price}. 현재 생산자는 없습니다(구 원장 판독 전용).",
            "stockbot/shared/contracts/trade_journal.py::ExitReason.SESSION_FORCED_FLAT(구 원장)",
        ),
        _spec(
            EventReason.STOP_ARMED_BREAKEVEN,
            ReasonCategory.STOP,
            ChartMarker.STOP_MOVE,
            "최대유리이탈 {mfe_r}R(무장 {arm_r}R)에 도달해 스톱을 {prev_stop} → {new_stop} 본전"
            " 레벨로 올렸습니다.",
            "stockbot/position/position_manager.py(reason=breakeven_armed)",
        ),
        _spec(
            EventReason.STOP_RAISED_TRAIL,
            ReasonCategory.STOP,
            ChartMarker.STOP_MOVE,
            "고점 {high_water} 기준 트레일로 스톱을 {prev_stop} → {new_stop} 로 올렸습니다.",
            "stockbot/position/position_manager.py(reason=trail_raise)",
        ),
        _spec(
            EventReason.STOP_RAISED_STRUCTURE,
            ReasonCategory.STOP,
            ChartMarker.STOP_MOVE,
            "확정 스윙 저 {swing_low} 아래로 구조 스톱을 {prev_stop} → {new_stop} 로 올렸습니다.",
            "stockbot/position/position_manager.py(reason=structure_lo_raise)",
        ),
        _spec(
            EventReason.STOP_RAISED_PYRAMID,
            ReasonCategory.STOP,
            ChartMarker.STOP_MOVE,
            "불타기 증량 후 총손실을 최초 1R 안에 묶기 위해 스톱을 {prev_stop} → {new_stop} 로"
            " 올렸습니다.",
            "stockbot/app/runtime/shadow_lifecycle.py::_apply_pyramid_add(STOP_MOVED)",
        ),
        _spec(
            EventReason.STOP_RAISED_TP1_BREAKEVEN,
            ReasonCategory.STOP,
            ChartMarker.STOP_MOVE,
            "1차 익절과 함께 스톱을 {prev_stop} → {new_stop} 본전으로 올렸습니다.",
            "stockbot/position/position_manager.py(reason=tp1_partial_breakeven_stop)",
        ),
        _spec(
            EventReason.STOP_RAISED_TP2_TRAIL,
            ReasonCategory.STOP,
            ChartMarker.STOP_MOVE,
            "2차 익절과 함께 트레일을 시작해 스톱을 {prev_stop} → {new_stop} 로 올렸습니다.",
            "stockbot/position/position_manager.py(reason=tp2_partial_start_trail)",
        ),
    )
)


#: ``position_manager`` 가 내는 reason 문자열 → 사유 코드. 키는 실코드 verbatim
#: (``stockbot/position/position_manager.py`` grep 2026-09-15). 동적 reason(재시나리오
#: ``f"{axis}_target_raise"`` 등)은 문자열로 열거할 수 없어 :func:`manage_event_reason` 이
#: action 축으로 처리한다.
MANAGE_REASON_EVENT_CODES: dict[str, EventReason] = {
    "breakeven_armed": EventReason.STOP_ARMED_BREAKEVEN,
    "trail_raise": EventReason.STOP_RAISED_TRAIL,
    "structure_lo_raise": EventReason.STOP_RAISED_STRUCTURE,
    "pyramid_add": EventReason.STOP_RAISED_PYRAMID,
    "tp1_partial_breakeven_stop": EventReason.STOP_RAISED_TP1_BREAKEVEN,
    "tp2_partial_start_trail": EventReason.STOP_RAISED_TP2_TRAIL,
}

#: 청산 사유(typed) → 사유 코드. ``TAKE_PROFIT`` 은 tier 로 갈리므로
#: :func:`exit_event_reason` 를 쓴다(이 표는 tier 무관 1:1 축만).
EXIT_REASON_EVENT_CODES: dict[ExitReason, EventReason] = {
    ExitReason.PROTECTIVE_STOP_HIT: EventReason.STOP_HIT_PROTECTIVE,
    ExitReason.BREAKEVEN_STOP_HIT: EventReason.STOP_HIT_BREAKEVEN,
    ExitReason.TRAILING_STOP_HIT: EventReason.STOP_HIT_TRAILING,
    ExitReason.TAKE_PROFIT: EventReason.TAKE_PROFIT_TARGET,
    ExitReason.PARTIAL_RISK_CUT: EventReason.PARTIAL_RISK_CUT,
    ExitReason.GIVEBACK_EXIT: EventReason.GIVEBACK,
    ExitReason.REVERSE_SIGNAL: EventReason.REVERSE_SIGNAL,
    ExitReason.TIME_STOP: EventReason.TIME_STOP,
    ExitReason.HOLDING_LIMIT: EventReason.HOLDING_LIMIT,
    ExitReason.SIGNAL_INVALIDATION: EventReason.SIGNAL_INVALIDATION,
    ExitReason.ANTICIPATORY_STOP: EventReason.ANTICIPATORY_STOP,
    ExitReason.CLOSE_CONFIRM_BREAK: EventReason.CLOSE_CONFIRM_BREAK,
    ExitReason.NEWS_INVALIDATION: EventReason.NEWS_INVALIDATION,
    ExitReason.SESSION_FORCED_FLAT: EventReason.SESSION_FORCED_FLAT,
    ExitReason.RISK_GOVERNOR_FLATTEN: EventReason.RISK_GOVERNOR_FLATTEN,
    ExitReason.NAV_BASIS_MIGRATION: EventReason.NAV_BASIS_MIGRATION,
    ExitReason.DATA_STALE_FORCED_EXIT: EventReason.STALE_FORCED_EXIT,
    ExitReason.MANUAL_OVERRIDE: EventReason.MANUAL_OVERRIDE,
    ExitReason.UNKNOWN_RECONCILED_EXIT: EventReason.UNKNOWN_RECONCILED_EXIT,
    ExitReason.EVICTED_NO_STRATEGY: EventReason.EVICTED_NO_STRATEGY,
}


def exit_event_reason(
    exit_reason: ExitReason | None, exit_tier: ExitTier | None = None
) -> EventReason | None:
    """청산 사유 + tier → 사유 코드. 미상(None)은 None(날조 금지).

    ``TAKE_PROFIT`` 만 tier 로 갈린다 — TP1/TP2 부분익절과 목표가 전량청산은 같은 사유 라벨을
    쓰지만 대표님이 보는 문장은 달라야 한다(부분 익절 + 스톱 상향 vs 계획 종료).
    """
    if exit_reason is None:
        return None
    if exit_reason is ExitReason.TAKE_PROFIT:
        if exit_tier is ExitTier.TP1:
            return EventReason.TAKE_PROFIT_TP1
        if exit_tier is ExitTier.TP2:
            return EventReason.TAKE_PROFIT_TP2
        return EventReason.TAKE_PROFIT_TARGET
    return EXIT_REASON_EVENT_CODES.get(exit_reason)


def manage_event_reason(manage_reason: str | None) -> EventReason | None:
    """``ManageResult.reason`` 문자열 → 사유 코드(**스톱 이동 축**). 미등록은 None.

    호출 지점은 전부 ``STOP_MOVED`` emit 앞이고 그 emit 은 ``new_stop > prev_stop`` 일 때만
    난다. 그래서 HOLD 3종(``hold``·``already_exited``·``data_unreliable_hold``)과 재시나리오
    (``*_target_raise``·``*_structure_raise``·``pattern_strategy_remap`` — 전부
    ``new_stop=position.current_stop`` 으로 반환)는 **여기 도달하지 않는다**. 도달하지 않는
    사유에 코드를 주면 원장에 없는 어휘가 화면에 존재하는 것처럼 보인다(원칙 A).
    """
    if not manage_reason:
        return None
    return MANAGE_REASON_EVENT_CODES.get(manage_reason)


def _fmt(value: object) -> str:
    """숫자 사실 1건 → 표시 문자열. 미상·비유한은 :data:`MISSING_FACT`(0 강등 금지)."""
    if isinstance(value, bool) or value is None:
        return MISSING_FACT
    if isinstance(value, (int, float)):
        number = float(value)
        if not math.isfinite(number):
            return MISSING_FACT
        if isinstance(value, int) or number.is_integer():
            return f"{int(number):,}"
        if abs(number) < 100:
            return f"{number:,.3f}".rstrip("0").rstrip(".")
        return f"{number:,.2f}".rstrip("0").rstrip(".")
    text = str(value).strip()
    return text or MISSING_FACT


class _FactMap(dict):
    """``str.format_map`` 용 — 미상 키를 KeyError 대신 :data:`MISSING_FACT` 로."""

    def __missing__(self, key: str) -> str:
        return MISSING_FACT


def clean_facts(facts: Mapping[str, object] | None) -> dict[str, object]:
    """생산자 dict → 원장에 각인 가능한 사실 dict. 미상(None)·비유한·bool 은 **버린다**.

    키를 지우는 것이 "0 으로 강등"보다 정직하다 — 렌더러가 부재 키를 :data:`MISSING_FACT` 로
    보여 주므로 화면에 "값이 없다"가 그대로 남는다. bool 을 버리는 이유는 ``True → 1`` 로
    렌더돼 숫자로 위장하기 때문이다.
    """
    if not facts:
        return {}
    out: dict[str, object] = {}
    for key, value in facts.items():
        if value is None or isinstance(value, bool):
            continue
        if isinstance(value, (int, float)):
            if math.isfinite(value):
                out[str(key)] = value
        elif isinstance(value, str) and value:
            out[str(key)] = value
    return out


def reason_stamp(
    code: EventReason | None, facts: Mapping[str, object] | None = None
) -> dict[str, object]:
    """이벤트 payload 에 병합할 additive 각인 ``{reason_code, reason_facts}``.

    ``code`` 가 None(미매핑 사유)이면 **빈 dict** — 없는 사유를 발명하지 않고 payload 를 구
    형상 그대로 둔다(구 소비자 byte-무영향). 사실이 없으면 ``reason_facts`` 키 자체를 넣지 않는다.
    """
    if code is None:
        return {}
    stamp: dict[str, object] = {"reason_code": code.value}
    cleaned = clean_facts(facts)
    if cleaned:
        stamp["reason_facts"] = cleaned
    return stamp


def reason_spec(code: EventReason | str | None) -> ReasonSpec | None:
    """사유 코드(enum 또는 원장 문자열) → 계약. 미등록/미상은 None(발명 금지)."""
    if code is None:
        return None
    if isinstance(code, EventReason):
        return REASON_SPECS.get(code)
    try:
        return REASON_SPECS.get(EventReason(str(code)))
    except ValueError:
        return None


def render_reason(
    code: EventReason | str | None, facts: Mapping[str, object] | None = None
) -> str | None:
    """사유 코드 + 사실 → 한국어 1문장(순수). 미등록 코드는 None.

    자리표시자에 대응하는 사실이 없으면 :data:`MISSING_FACT` 로 남는다 — 화면이 "값이 없다"를
    보게 하기 위해서다(0·빈칸으로 숨기지 않는다, 원칙 D).
    """
    spec = reason_spec(code)
    if spec is None:
        return None
    mapping = _FactMap()
    for key, value in (facts or {}).items():
        mapping[str(key)] = _fmt(value)
    return spec.template.format_map(mapping)


def reason_marker(code: EventReason | str | None) -> str | None:
    """사유 코드 → 차트/목록 마커 토큰. 미등록은 None."""
    spec = reason_spec(code)
    return spec.marker.value if spec is not None else None


def reason_category(code: EventReason | str | None) -> str | None:
    """사유 코드 → 계열 토큰. 미등록은 None."""
    spec = reason_spec(code)
    return spec.category.value if spec is not None else None


def describe_reason(
    code: EventReason | str | None, facts: Mapping[str, object] | None = None
) -> dict[str, object]:
    """표면이 한 번에 쓰는 투영: ``{reason_code, reason_text, reason_category, marker}``.

    미등록/미상 코드는 전 필드 None — 화면이 "사유 미각인(구 원장)"을 그대로 표시한다.
    """
    spec = reason_spec(code)
    if spec is None:
        return {
            "reason_code": str(code) if code else None,
            "reason_text": None,
            "reason_category": None,
            "marker": None,
        }
    return {
        "reason_code": spec.code.value,
        "reason_text": render_reason(spec.code, facts),
        "reason_category": spec.category.value,
        "marker": spec.marker.value,
    }


__all__ = [
    "EXIT_REASON_EVENT_CODES",
    "MANAGE_REASON_EVENT_CODES",
    "MISSING_FACT",
    "REASON_SPECS",
    "ChartMarker",
    "EventReason",
    "ReasonCategory",
    "ReasonSpec",
    "clean_facts",
    "describe_reason",
    "exit_event_reason",
    "manage_event_reason",
    "reason_category",
    "reason_marker",
    "reason_spec",
    "reason_stamp",
    "render_reason",
]
