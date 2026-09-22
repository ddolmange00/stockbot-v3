"""US fill/reconcile (U5) — ccnl 체결진실 → OSM 델타 적용 + 브로커진실 대조 (fail-closed).

★ postmortem 핵심 완결: 체결은 오직 ccnl ``ft_ccld_qty`` 누적에서만 OSM 으로 흘러든다. 발주 응답
(rt_cd=0)은 ACK(접수)까지만 — FILL 은 여기서. 델타 방식(ccnl 누적 - OSM 누적)이라 재폴링 이중계상 0.

reconcile 원칙(order-path floor): 로컬 OSM 과 브로커 진실(nccs 미체결·ccnl 체결)이 어긋나면 **UNKNOWN**
으로 표시해 신규 진입을 동결한다(naked/유령 포지션 방지). 애매함 = 차단이 fail-safe.

순수(네트워크 무관): 조회 결과(UsFill/UsOpenOrder)를 주입받아 OSM 을 구동한다 — I/O 는 러너가 배선.
"""
from __future__ import annotations

import logging

from stockbot.execution.us_order_query import UsFill, UsOpenOrder
from stockbot.execution.us_order_state import (
    UsOrderEvent,
    UsOrderState,
    UsOrderStateError,
    UsOrderStateMachine,
    UsOrderTransition,
)

logger = logging.getLogger(__name__)


def apply_fills(
    osm: UsOrderStateMachine,
    fills: tuple[UsFill, ...] | list[UsFill],
    *,
    at_utc: str,
) -> list[UsOrderTransition]:
    """ccnl 체결진실을 OSM 에 델타 적용. 반환 = 수용된 전이들(감사·원장 emit 용).

    - 발주 응답 유실(OSM PENDING_SUBMIT)인데 ccnl 에 체결이 보이면 **먼저 ACK**(브로커가 접수했다는
      진실) → 그 다음 FILL 델타(lost-ack 복구·submit 예외 후 naked 오판 차단).
    - 델타 = ccnl 누적 - OSM 누적. <=0 이면 무동작(재폴링 멱등). OSM 이 모르는 ODNO 는 skip(호출자가
      추적 안 하는 주문 — reconcile_open_orders 가 별도로 유령 탐지).
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    by_odno: dict[str, int] = {}
    for f in fills:  # 같은 ODNO 여러 행이면 최대 누적 채택(ccnl 은 누적/부분 혼재 가능)
        by_odno[f.odno] = max(by_odno.get(f.odno, 0), f.ccld_qty)

    out: list[UsOrderTransition] = []
    for odno, ccnl_cum in by_odno.items():
        try:
            state = osm.state_of(odno)
        except UsOrderStateError:  # 추적 안 하는 ODNO(다른 세션/수동주문) = skip
            continue
        if state in (UsOrderState.CREATED, UsOrderState.REJECTED, UsOrderState.CANCELLED,
                     UsOrderState.EXPIRED, UsOrderState.FAILED_SAFE_MODE):
            continue
        if state is UsOrderState.PENDING_SUBMIT:  # lost-ack 복구
            t = osm.apply(odno, UsOrderEvent.ACK, at_utc=at_utc, detail="reconcile:lost_ack")
            if t.accepted:
                out.append(t)
        # 델타 = ccnl 누적 - OSM 누적(SSOT). <=0 = 재폴링 멱등(무동작).
        delta = ccnl_cum - osm.cum_filled(odno)
        if delta > 0:
            t = osm.apply(odno, UsOrderEvent.FILL, at_utc=at_utc, fill_qty=delta,
                          detail="reconcile:ccnl")
            if t.accepted:
                out.append(t)
    return out


def reconcile_open_orders(
    osm: UsOrderStateMachine,
    tracked_odnos: set[str],
    open_orders: tuple[UsOpenOrder, ...] | list[UsOpenOrder],
    *,
    at_utc: str,
) -> list[UsOrderTransition]:
    """로컬 OSM working 주문 vs 브로커 nccs 미체결 대조. 불일치 = UNKNOWN(진입 동결·fail-closed).

    - OSM 이 working(ACKNOWLEDGED/PARTIALLY_FILLED/PENDING_*)이라 믿는데 브로커 nccs 에도 없고
      (=체결/취소/거부됐을 수 있음) 이 함수만으론 운명 불명 → MARK_UNKNOWN. 러너가 ccnl 로 RESOLVE.
    - 브로커 nccs 에 있는데 OSM 이 모르는 ODNO = 유령 주문(수동/타세션/유실) → 로그 경고(호출자가
      HALT 판단 — 여기선 OSM 을 만들지 않는다: 추적 안 하는 주문에 상태를 날조하지 않음).
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    broker_open = {o.odno for o in open_orders}
    out: list[UsOrderTransition] = []
    working = {UsOrderState.ACKNOWLEDGED, UsOrderState.PARTIALLY_FILLED,
               UsOrderState.PENDING_CANCEL}
    for odno in tracked_odnos:
        try:
            state = osm.state_of(odno)
        except UsOrderStateError:
            continue
        if state in working and odno not in broker_open:
            t = osm.apply(odno, UsOrderEvent.MARK_UNKNOWN, at_utc=at_utc,
                          detail="reconcile:not_in_broker_open")
            if t.accepted:
                out.append(t)
    ghosts = broker_open - tracked_odnos
    if ghosts:
        logger.warning("us reconcile: broker has untracked open orders (ghosts): %s",
                       sorted(ghosts))
    return out
