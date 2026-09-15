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
  - ``reverse_signal``              -> FULL_EXIT  → REVERSE_SIGNAL(STR-19·FINAL)
  - ``time_stop``                   -> FULL_EXIT  → TIME_STOP(M-7·FINAL)
  - ``holding_limit``               -> FULL_EXIT  → HOLDING_LIMIT(STR-16·FINAL)
  - ``close_confirm_break``         -> FULL_EXIT  → CLOSE_CONFIRM_BREAK(M-8·FINAL)
  - ``trail_raise`` / ``hold`` / ``data_unreliable_hold`` / ``already_exited`` -> 청산 아님(None)

stop 분기(추가 데이터 없이, Position 필드로 — W2-1 이후 stop 2 + entry 1): ``stop_hit`` 시
``current_stop`` 이 ``initial_stop`` 과
같으면(=한 번도 raise 안 됨) PROTECTIVE_STOP_HIT, 크면 TRAILING_STOP_HIT.  Position invariant 상
``current_stop >= initial_stop`` 보장(raise-only).

F8(2026-07-06) breakeven 축 분리: ``current_stop > initial_stop`` 인 stop_hit 은 stop 을 *올린 주체*가
①INITIAL_RISK 의 pre-TP1 breakeven-arm(``arm_breakeven_stop``·reason "breakeven_armed") 인지 ②RUNNER 의
trail(``trail_stop``) 인지로 갈린다.  ``position_state`` 미전달(None)이면 종전 이분법(TRAILING) 유지 =
하위호환(신 라벨 additive·구 레코드 재해석 없음). governor(flow/09 배선 시)는 typed ``ExitReason`` 을
``governor_exit_reason`` 으로 직접 전달(string 미발명, 원칙 A).

W2-1(2026-09-05 정직화): F8 은 "INITIAL_RISK 에서 stop 을 올리는 유일 경로가 arm_breakeven"이라는
전제로 ``position_state`` 만 봤는데 그 전제는 **거짓**이다 — 같은 상태에서 구조 트레일(branch 3.43
``structure_lo_raise``)도 stop 을 올린다. 그 결과 9/4 KR 실체결 2건이 **평단보다 낮은 가격**에 스톱아웃
되고도 ``BREAKEVEN_STOP_HIT``(-0.082R·-0.480R) 으로 기록돼 원장이 "본전에서 나왔다"고 거짓말했다.
이제 breakeven 라벨은 **스톱 레벨이 평단 이상**일 때만 붙인다(``entry_price`` 전달 시). 판정 축은 체결
가격 모양이 아니라 이 모듈의 계약대로 "청산 주문을 만든 레벨"이다 — arm 은 entry+lock_r*R(>=entry)에
서므로 진짜 본전 청산은 그대로 BREAKEVEN 이고, 평단 아래로 올린 스톱은 사실대로 TRAILING_STOP_HIT
(= 올려둔 스톱이 맞았으나 손실)로 남는다. ``entry_price`` 미전달(None) = 종전 판정(하위호환).
"""

from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.position.models import PositionState
from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

# position_manager 가 HOLD/TRAIL 로 내는 reason — 청산이 아니다(STOP_MOVED 또는 무이벤트). verbatim.
_NON_EXIT_REASONS: frozenset[str] = frozenset(
    {"trail_raise", "hold", "data_unreliable_hold", "already_exited"}
)


@dataclass(frozen=True)
class ExitClassification:
    """한 청산 leg 의 사유 + tier (map_exit_reason 산출)."""

    exit_reason: ExitReason
    exit_tier: ExitTier


def _at_or_above_breakeven(current_stop: float, entry_price: float | None) -> bool:
    """올려둔 스톱이 평단 이상인가(= 본전 라벨 자격). 평단 미전달/비유한 = 종전 판정 유지(True).

    미전달을 True 로 두는 것은 하위호환(구 호출부·구 레코드 재해석 금지)이며, 새 호출부는 전부
    ``entry_price`` 를 넘긴다(shadow_lifecycle·trade_journal_sink). rel_tol 은 protective 판정과 같은
    부동소수 여유(1e-9) — 정확히 평단에 선 arm(lock_r=0)이 반올림으로 탈락하지 않게.
    """
    if entry_price is None or not math.isfinite(entry_price):
        return True
    return current_stop >= entry_price or math.isclose(
        current_stop, entry_price, rel_tol=1e-9, abs_tol=1e-9
    )


def map_exit_reason(
    position_manager_reason: str,
    current_stop: float,
    initial_stop: float,
    *,
    governor_exit_reason: ExitReason | None = None,
    position_state: PositionState | None = None,
    entry_price: float | None = None,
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
        elif position_state is PositionState.INITIAL_RISK and _at_or_above_breakeven(
            current_stop, entry_price
        ):
            # stop 을 평단 이상으로 올린 뒤 맞은 pre-TP1 stop = 진짜 본전(이상) 청산(F8·W2-1).
            reason = ExitReason.BREAKEVEN_STOP_HIT
        else:
            # TP1_LOCKED/RUNNER, state 미전달(하위호환), 또는 INITIAL_RISK 인데 올린 스톱이 평단
            # **아래**(구조 트레일 등) = 본전이 아니라 조여둔 스톱에 맞은 손실 = TRAILING.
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

    # STR-19 역신호(branch 3.42 `reverse_signal`): 구조 붕괴 ∧ 다축 EXIT lean ∧ 패자 → 전량 청산.
    # 구 매핑엔 이 행이 없어 **기본 ON**(`reverse_signal_enabled=True`)인 실발화 청산이 전부 아래
    # UNKNOWN fallthrough 로 새고 alpha cohort 에서도 제외됐다 — 사유 미기록 결함 수리.
    if position_manager_reason == "reverse_signal":
        return ExitClassification(ExitReason.REVERSE_SIGNAL, ExitTier.FINAL)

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

    # STR-16 보유 상한(거래일) 초과 청산 → 전용 사유(FINAL leg). ``TIME_STOP`` 에 접지 않는다:
    # time-stop 은 "한 번도 안 움직였다"(정체 ∧ MFE 미달 조건부)이고 이쪽은 "SWING 지평이 만료됐다"
    # (무조건 달력 상한)라 두 축이 다르다(``position/time_stop.py`` 선언 "distinct in the cohort").
    if position_manager_reason == "holding_limit":
        return ExitClassification(ExitReason.HOLDING_LIMIT, ExitTier.FINAL)

    # 모르는 reason — 발명하지 않고 honest UNKNOWN(research: setup edge 오염 방지 위해 cohort 제외 사유).
    return ExitClassification(ExitReason.UNKNOWN_RECONCILED_EXIT, ExitTier.NONE)


__all__ = ["ExitClassification", "map_exit_reason"]
