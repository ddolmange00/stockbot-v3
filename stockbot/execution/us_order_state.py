"""US order state machine v1 (U5) — pure·offline·PENDING 합법 (V2 postmortem 반영).

KR ``stockbot/execution/order_state_machine.py``(FORBIDDEN·라이브 주문 안전코어)의 **충실한 미러** —
승격은 KR/US 둘 다 안정화 후 별도 리팩터(us_flow/execute/research.md §3). 여기 핵심은 V2 사고
(`docs/reference/v2_us_autotrade_postmortem_2026-05-15.md`)를 **전이 규칙으로 강제**하는 것:

  발주 응답 ``rt_cd=0`` = 접수(ACKNOWLEDGED) ≠ 체결. FILL 이벤트는 오직 별도 체결조회(ccnl)
  폴링에서 ``ft_ccld_qty`` 누적이 관측될 때만 발생한다 — 발주 성공을 체결로 오인하면 stub churn
  (-15.9% DD)이 재발한다. 이 머신은 그 오인을 (state, event) 전이표로 **구조적으로 불가**하게 만든다.

pure: network·env·시계 무관(``at_utc`` 주입). transition 은 (rejected 도) OrderTransition 감사단위로
반환 — sink 는 상위(reconciler/journal)가 배선. 불변식 위반(미지 order_id·overfill·불법 resolve
타깃)만 fail-loud(UsOrderStateError), 단순 (state,event) 불법은 rejected 결과 반환(예외 아님).
"""
from __future__ import annotations

import threading
from dataclasses import dataclass
from enum import StrEnum
from typing import Any


class UsOrderState(StrEnum):
    CREATED = "created"                    # 로컬 생성·미발주
    PENDING_SUBMIT = "pending_submit"      # 발주 요청 in-flight
    ACKNOWLEDGED = "acknowledged"          # rt_cd=0 접수·resting·무체결 (★ PENDING 합법 상태)
    PARTIALLY_FILLED = "partially_filled"  # ccnl 폴링 부분체결
    FILLED = "filled"                      # 전량 체결 (terminal·성공)
    PENDING_CANCEL = "pending_cancel"      # 취소 요청 in-flight
    CANCELLED = "cancelled"                # 취소 확인 (terminal)
    REJECTED = "rejected"                  # 브로커 거부 (terminal)
    EXPIRED = "expired"                    # 세션/시장 만료 (terminal·LOC 미체결 등)
    UNKNOWN = "unknown"                    # 로컬/브로커 불일치 → 신규 진입 차단
    FAILED_SAFE_MODE = "failed_safe_mode"  # 복구불가 → halt (terminal·실패)


class UsOrderEvent(StrEnum):
    SUBMIT = "submit"
    ACK = "ack"                            # rt_cd=0 (★ FILL 아님)
    FILL = "fill"                          # ccnl ft_ccld_qty 누적 관측 (★ 유일 체결 경로)
    REJECT = "reject"
    REQUEST_CANCEL = "request_cancel"
    CONFIRM_CANCEL = "confirm_cancel"
    CANCEL_REJECTED = "cancel_rejected"
    EXPIRE = "expire"
    MARK_UNKNOWN = "mark_unknown"
    RESOLVE = "resolve"
    FAIL_SAFE = "fail_safe"


TERMINAL_STATES: frozenset[UsOrderState] = frozenset({
    UsOrderState.FILLED, UsOrderState.CANCELLED, UsOrderState.REJECTED,
    UsOrderState.EXPIRED, UsOrderState.FAILED_SAFE_MODE,
})
# 운명 불확실/halt = 신규 진입 동결(order-path safety floor).
BLOCKING_STATES: frozenset[UsOrderState] = frozenset({
    UsOrderState.UNKNOWN, UsOrderState.FAILED_SAFE_MODE,
})
_RESOLVABLE_TARGETS: frozenset[UsOrderState] = frozenset({
    UsOrderState.ACKNOWLEDGED, UsOrderState.PARTIALLY_FILLED, UsOrderState.FILLED,
    UsOrderState.CANCELLED, UsOrderState.REJECTED, UsOrderState.EXPIRED,
})

# ★ 핵심: PENDING_SUBMIT 에서 FILL 로 직행하는 전이가 없다(ACK 만 허용) — rt_cd=0=체결 오인 구조 차단.
_BASE_ALLOWED: dict[UsOrderState, frozenset[UsOrderEvent]] = {
    UsOrderState.CREATED: frozenset({UsOrderEvent.SUBMIT}),
    UsOrderState.PENDING_SUBMIT: frozenset({
        UsOrderEvent.ACK, UsOrderEvent.REJECT, UsOrderEvent.EXPIRE,
    }),
    UsOrderState.ACKNOWLEDGED: frozenset({
        UsOrderEvent.FILL, UsOrderEvent.REQUEST_CANCEL, UsOrderEvent.EXPIRE,
    }),
    UsOrderState.PARTIALLY_FILLED: frozenset({
        UsOrderEvent.FILL, UsOrderEvent.REQUEST_CANCEL, UsOrderEvent.EXPIRE,
    }),
    UsOrderState.PENDING_CANCEL: frozenset({
        UsOrderEvent.CONFIRM_CANCEL, UsOrderEvent.CANCEL_REJECTED, UsOrderEvent.FILL,
        UsOrderEvent.EXPIRE,
    }),
    UsOrderState.UNKNOWN: frozenset({UsOrderEvent.RESOLVE}),
}


def allowed_events(state: UsOrderState) -> frozenset[UsOrderEvent]:
    """``state`` 에서 합법인 이벤트. terminal=없음. UNKNOWN=RESOLVE+FAIL_SAFE. 그 외 비terminal은
    MARK_UNKNOWN/FAIL_SAFE 상시 탈출구 가산(로컬/브로커 불일치·복구불가는 어디서든 진입 가능)."""
    if state in TERMINAL_STATES:
        return frozenset()
    base = _BASE_ALLOWED.get(state, frozenset())
    if state is UsOrderState.UNKNOWN:
        return base | {UsOrderEvent.FAIL_SAFE}
    return base | {UsOrderEvent.MARK_UNKNOWN, UsOrderEvent.FAIL_SAFE}


_EVENT_TARGET: dict[UsOrderEvent, UsOrderState] = {
    UsOrderEvent.SUBMIT: UsOrderState.PENDING_SUBMIT,
    UsOrderEvent.ACK: UsOrderState.ACKNOWLEDGED,
    UsOrderEvent.REJECT: UsOrderState.REJECTED,
    UsOrderEvent.REQUEST_CANCEL: UsOrderState.PENDING_CANCEL,
    UsOrderEvent.CONFIRM_CANCEL: UsOrderState.CANCELLED,
    UsOrderEvent.EXPIRE: UsOrderState.EXPIRED,
    UsOrderEvent.MARK_UNKNOWN: UsOrderState.UNKNOWN,
    UsOrderEvent.FAIL_SAFE: UsOrderState.FAILED_SAFE_MODE,
    # FILL·CANCEL_REJECTED·RESOLVE 은 문맥 의존(아래 _resolve_target) — 표에 넣지 않음.
}


class UsOrderStateError(ValueError):
    """배선 버그(미지/중복 order_id·overfill·불법 resolve 타깃·인자 누락). 단순 불법 (state,event)는
    예외가 아니라 rejected 결과 반환."""


@dataclass(frozen=True)
class UsOrderTransition:
    order_id: str
    symbol: str
    from_state: UsOrderState
    to_state: UsOrderState
    event: UsOrderEvent
    at_utc: str
    cum_filled_qty: int
    accepted: bool
    detail: str = ""
    fill_qty: int | None = None
    fill_price: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "order_id": self.order_id, "symbol": self.symbol,
            "from_state": self.from_state.value, "to_state": self.to_state.value,
            "event": self.event.value, "at_utc": self.at_utc,
            "cum_filled_qty": self.cum_filled_qty, "accepted": self.accepted,
            "detail": self.detail, "fill_qty": self.fill_qty, "fill_price": self.fill_price,
        }


@dataclass
class _OrderRec:
    order_id: str
    symbol: str
    target_qty: int
    state: UsOrderState
    cum_filled_qty: int = 0


class UsOrderStateMachine:
    """order_id 별 상태·누적체결 추적. thread-safe(단일 Lock). 순수(I/O 없음)."""

    def __init__(self) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._lock = threading.Lock()
        self._orders: dict[str, _OrderRec] = {}

    def create(self, order_id: str, symbol: str, target_qty: int) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if target_qty < 1:
            raise UsOrderStateError(f"target_qty must be >= 1, got {target_qty}")
        with self._lock:
            if order_id in self._orders:
                raise UsOrderStateError(f"duplicate order_id: {order_id}")
            self._orders[order_id] = _OrderRec(order_id, symbol, target_qty,
                                               UsOrderState.CREATED)

    def state_of(self, order_id: str) -> UsOrderState:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            return self._get(order_id).state

    def cum_filled(self, order_id: str) -> int:
        """현재 누적 체결수량(SSOT — reconciler 델타 계산의 기준). 미지 order_id = fail-loud."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            return self._get(order_id).cum_filled_qty

    def blocks_new_entries(self) -> bool:
        """어느 주문이라도 BLOCKING 상태면 신규 진입 동결(order-path floor)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            return any(r.state in BLOCKING_STATES for r in self._orders.values())

    def _get(self, order_id: str) -> _OrderRec:
        rec = self._orders.get(order_id)
        if rec is None:
            raise UsOrderStateError(f"unknown order_id: {order_id}")
        return rec

    def _resolve_target(
        self, rec: _OrderRec, event: UsOrderEvent, *, fill_qty: int | None,
        resolve_to: UsOrderState | None,
    ) -> UsOrderState:
        if event is UsOrderEvent.FILL:
            if fill_qty is None or fill_qty < 1:
                raise UsOrderStateError("FILL requires fill_qty >= 1")
            new_cum = rec.cum_filled_qty + fill_qty
            if new_cum > rec.target_qty:
                raise UsOrderStateError(
                    f"overfill: {new_cum} > target {rec.target_qty} ({rec.order_id})"
                )
            return UsOrderState.FILLED if new_cum >= rec.target_qty else UsOrderState.PARTIALLY_FILLED
        if event is UsOrderEvent.CANCEL_REJECTED:
            # 취소 거부 = 여전히 working — 부분체결 있었으면 PARTIALLY_FILLED 로, 아니면 ACKNOWLEDGED.
            return (UsOrderState.PARTIALLY_FILLED if rec.cum_filled_qty > 0
                    else UsOrderState.ACKNOWLEDGED)
        if event is UsOrderEvent.RESOLVE:
            if resolve_to is None or resolve_to not in _RESOLVABLE_TARGETS:
                raise UsOrderStateError(f"RESOLVE needs a concrete broker fate, got {resolve_to}")
            return resolve_to
        return _EVENT_TARGET[event]

    def apply(
        self, order_id: str, event: UsOrderEvent, *, at_utc: str,
        fill_qty: int | None = None, fill_price: float | None = None,
        resolve_to: UsOrderState | None = None, detail: str = "",
    ) -> UsOrderTransition:
        """(order_id,event) 적용. 불법 (state,event)면 accepted=False 전이(예외 아님·상태 불변).
        배선 버그(미지 id·overfill·인자 누락)만 UsOrderStateError."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            rec = self._get(order_id)
            frm = rec.state
            if event not in allowed_events(frm):
                return UsOrderTransition(
                    order_id, rec.symbol, frm, frm, event, at_utc, rec.cum_filled_qty,
                    accepted=False, detail=detail or f"illegal {event} from {frm}",
                )
            to = self._resolve_target(rec, event, fill_qty=fill_qty, resolve_to=resolve_to)
            if event is UsOrderEvent.FILL:
                rec.cum_filled_qty += fill_qty  # type: ignore[operator]
            rec.state = to
            return UsOrderTransition(
                order_id, rec.symbol, frm, to, event, at_utc, rec.cum_filled_qty,
                accepted=True, detail=detail, fill_qty=fill_qty, fill_price=fill_price,
            )

    def resolve_from_broker(
        self, order_id: str, *, broker_ccld_qty: int, at_utc: str,
        resolve_to: UsOrderState, detail: str = "",
    ) -> UsOrderTransition:
        """UNKNOWN 주문을 브로커 진실로 해소하며 ``cum_filled_qty`` 를 정합(F4·research §4-b).

        ``apply(FILL)`` 은 UNKNOWN 에서 불가하므로(allowed_events) 이 경로로만 해소한다. ``broker_ccld_qty``
        = ccnl 누적 체결(진실). cum 을 그 절대값으로 **set**(델타 아님 → 재폴링 멱등)한 뒤 RESOLVE 한다 —
        resolve 후 cum 이 어긋나 재진입/원장이 틀어지던 F4 결함(RESOLVE 가 cum 미조정)을 구조 차단.

        UNKNOWN 상태에서만·resolve_to 는 concrete broker fate(_RESOLVABLE_TARGETS)만·overfill fail-loud.
        반환 ``fill_qty`` = 이번에 새로 반영된 체결(broker 누적 - 기존 cum·>0 일 때) — 러너가 원장/포지션
        갱신 시 참조(체결가는 ccnl 진실에서 러너가 별도 소싱)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            rec = self._get(order_id)
            if rec.state is not UsOrderState.UNKNOWN:
                raise UsOrderStateError(
                    f"resolve_from_broker requires UNKNOWN state, got {rec.state} ({order_id})"
                )
            if resolve_to not in _RESOLVABLE_TARGETS:
                raise UsOrderStateError(f"RESOLVE needs a concrete broker fate, got {resolve_to}")
            if broker_ccld_qty < 0 or broker_ccld_qty > rec.target_qty:
                raise UsOrderStateError(
                    f"broker_ccld_qty {broker_ccld_qty} out of range [0,{rec.target_qty}] ({order_id})"
                )
            prior = rec.cum_filled_qty
            rec.cum_filled_qty = broker_ccld_qty  # 브로커 진실로 정합(F4)
            frm = rec.state
            rec.state = resolve_to
            newly = broker_ccld_qty - prior
            return UsOrderTransition(
                order_id, rec.symbol, frm, resolve_to, UsOrderEvent.RESOLVE, at_utc,
                rec.cum_filled_qty, accepted=True,
                detail=detail or f"resolve cum {prior}->{broker_ccld_qty}",
                fill_qty=newly if newly > 0 else None,
            )
