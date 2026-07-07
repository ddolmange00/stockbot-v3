"""position_manager 실 reason 문자열 → ExitReason/tier 매핑 (순수·테스트핀·flow/10 §3).

``position_manager.PositionManager.manage`` 가 산출하는 reason 문자열(실코드 verbatim, 2026-06-26 grep)
을 청산 사유 taxonomy(:class:`ExitReason`)로 분류한다. "체결 후 가격 모양"이 아니라 "청산 주문을 만든
원인"을 기록(research §1).

실 reason(engine/position/position_manager.py):
  - ``stop_hit``                    -> FULL_EXIT  → PROTECTIVE/TRAILING (stop 위치로 분기)
  - ``tp1_partial_breakeven_stop``  -> PARTIAL_EXIT → TAKE_PROFIT(TP1)
  - ``tp2_partial_start_trail``     -> PARTIAL_EXIT → TAKE_PROFIT(TP2)
  - ``partial_risk_cut``            -> PARTIAL_EXIT → PARTIAL_RISK_CUT(M-9·tier NONE)
  - ``giveback``                    -> FULL_EXIT  → GIVEBACK_EXIT(M-3·FINAL)
  - ``time_stop``                   -> FULL_EXIT  → TIME_STOP(M-7·FINAL)
  - ``close_confirm_break``         -> FULL_EXIT  → CLOSE_CONFIRM_BREAK(M-8·FINAL)
  - ``trail_raise`` / ``hold`` / ``data_unreliable_hold`` / ``already_exited`` -> 청산 아님(None)

stop 분기(추가 데이터 없이, Position 두 필드로): ``stop_hit`` 시 ``current_stop`` 이 ``initial_stop`` 과
같으면(=한 번도 raise 안 됨) PROTECTIVE_STOP_HIT, 크면 TRAILING_STOP_HIT.  Position invariant 상
``current_stop >= initial_stop`` 보장(raise-only).

F8(2026-07-06) breakeven 축 분리: ``current_stop > initial_stop`` 인 stop_hit 은 stop 을 *올린 주체*가
①INITIAL_RISK 의 pre-TP1 breakeven-arm(``arm_breakeven_stop``·reason "breakeven_armed") 인지 ②RUNNER 의
trail(``trail_stop``) 인지로 갈린다. 이 provenance 는 청산 틱의 ``position.state`` 로 이미 구분 가능하다 —
INITIAL_RISK 에서 stop 을 올리는 유일 경로가 arm_breakeven 이기 때문(branch 3.5; TP1 은 상태를 벗어남). 따라서
``position_state == INITIAL_RISK`` 이면 BREAKEVEN_STOP_HIT, 그 외(TP1_LOCKED/RUNNER)는 종전대로
TRAILING_STOP_HIT.  ``position_state`` 미전달(None)이면 종전 이분법(TRAILING) 유지 = 하위호환(신 라벨 additive·
구 레코드 재해석 없음). governor(flow/09 배선 시)는 typed ``ExitReason`` 을 ``governor_exit_reason`` 으로 직접
전달(string 미발명, 원칙 A).
"""

from __future__ import annotations

import math
from dataclasses import dataclass

from engine.position.models import PositionState
from engine.shared.contracts.trade_journal import ExitReason, ExitTier

# position_manager 가 HOLD/TRAIL 로 내는 reason — 청산이 아니다(STOP_MOVED 또는 무이벤트). verbatim.
_NON_EXIT_REASONS: frozenset[str] = frozenset(
    {"trail_raise", "hold", "data_unreliable_hold", "already_exited"}
)


@dataclass(frozen=True)
class ExitClassification:
    """한 청산 leg 의 사유 + tier (map_exit_reason 산출)."""

    exit_reason: ExitReason
    exit_tier: ExitTier


def map_exit_reason(
    position_manager_reason: str,
    current_stop: float,
    initial_stop: float,
    *,
    governor_exit_reason: ExitReason | None = None,
    position_state: PositionState | None = None,
) -> ExitClassification | None:
    """reason → ExitClassification. 청산 아니면 ``None`` (caller 는 EXIT_SIGNAL/TRADE_CLOSED emit 안 함).

    - governor(flow/09)가 typed ExitReason 을 주면 그것을 우선(FINAL leg) — time_stop/invalidation/
      risk-flatten/stale 강제 청산은 전량 청산이므로 tier=FINAL.
    - 알려진 비-청산 reason → ``None``.
    - 미매핑 reason 이 청산 경로에 도달 → UNKNOWN_RECONCILED_EXIT(honest 라벨·날조/탈락 금지, fail-loud 아님).
    """
    if governor_exit_reason is not None:
        return ExitClassification(governor_exit_reason, ExitTier.FINAL)

    if position_manager_reason in _NON_EXIT_REASONS:
        return None

    if position_manager_reason == "stop_hit":
        # raise-only invariant: current_stop >= initial_stop. 같으면 한 번도 안 올린 보호 stop.
        protective = math.isclose(current_stop, initial_stop, rel_tol=1e-9, abs_tol=1e-9)
        if protective:
            reason = ExitReason.PROTECTIVE_STOP_HIT
        elif position_state is PositionState.INITIAL_RISK:
            # stop 을 올렸는데 아직 INITIAL_RISK = pre-TP1 breakeven-arm 이 유일 원인(F8).
            reason = ExitReason.BREAKEVEN_STOP_HIT
        else:
            # TP1_LOCKED/RUNNER, 또는 state 미전달(하위호환) = 종전 TRAILING 분류.
            reason = ExitReason.TRAILING_STOP_HIT
        return ExitClassification(reason, ExitTier.FINAL)

    if position_manager_reason == "tp1_partial_breakeven_stop":
        return ExitClassification(ExitReason.TAKE_PROFIT, ExitTier.TP1)

    if position_manager_reason == "tp2_partial_start_trail":
        return ExitClassification(ExitReason.TAKE_PROFIT, ExitTier.TP2)

    # M-9 부분 손절: 미실현 손실 중 스탑 침투 시 수량 축소(부분 청산·이익 아님). 잔량은 계속 관리되므로
    # 최종 leg 아님 → tier=NONE(TP 사다리가 아닌 단일 리스크-축소 partial). TAKE_PROFIT 로 오분류하면
    # cohort 익절 통계를 오염(손실 중 축소를 이익으로 계상) → 전용 ExitReason.
    if position_manager_reason == "partial_risk_cut":
        return ExitClassification(ExitReason.PARTIAL_RISK_CUT, ExitTier.NONE)

    # M-3 giveback: MFE 도달 후 고점 대비 반납률 초과 → 잔량 전량 청산(FINAL leg·이익보호 축).
    if position_manager_reason == "giveback":
        return ExitClassification(ExitReason.GIVEBACK_EXIT, ExitTier.FINAL)

    # M-7 time-stop: dead money(진입 후 정체·MFE 미달) 청산 → 잔량 전량(FINAL leg).
    if position_manager_reason == "time_stop":
        return ExitClassification(ExitReason.TIME_STOP, ExitTier.FINAL)

    # M-6 news-invalidation: 보유 중 DART 악재공시 → 즉시 전량 청산(FINAL leg·override 축).
    # ⚠️ shadow 경로(shadow_lifecycle.consider_news_invalidation)는 typed ExitReason 으로 직접
    # _force_full_exit(ANTICIPATORY_STOP 동형)라 이 매핑을 경유하지 않는다 — 이 행은 live 배선
    # (order_loop, S0D M-6 잔여) 이 reason 문자열 경로로 올 때 UNKNOWN 오분류를 막는 어휘 등록.
    if position_manager_reason == "news_invalidation":
        return ExitClassification(ExitReason.NEWS_INVALIDATION, ExitTier.FINAL)

    # M-8 close-confirm break: 보유 중 구조(지지) 세션 마감 확정가 이탈 → 전량 청산(FINAL leg·override 축).
    # ⚠️ shadow 경로(shadow_lifecycle.consider_close_confirm_break)는 news/anticipatory 동형으로 typed
    # ExitReason 을 직접 _force_full_exit 라 이 매핑을 경유하지 않는다 — 이 행은 live 배선(order_loop, 잔여)
    # 이 reason 문자열 경로로 올 때 UNKNOWN 오분류를 막는 어휘 등록.
    if position_manager_reason == "close_confirm_break":
        return ExitClassification(ExitReason.CLOSE_CONFIRM_BREAK, ExitTier.FINAL)

    # 모르는 reason — 발명하지 않고 honest UNKNOWN(research: setup edge 오염 방지 위해 cohort 제외 사유).
    return ExitClassification(ExitReason.UNKNOWN_RECONCILED_EXIT, ExitTier.NONE)


__all__ = ["ExitClassification", "map_exit_reason"]
