"""US order churn guard (U5) — 반복 발주 원천 차단 (V2 postmortem §4 승계).

V2 사고: rt_cd=0 을 체결로 오인 → STUB 반복 매도/재매수 churn → -15.9% DD. 방어 2겹:
  ①intent 멱등키: (symbol, side, plan_id) 동일 의도의 중복 발주를 in-flight/최근 창에서 차단.
  ②per-symbol rate cap: 심볼당 N회/윈도우 상한(스톰 차단). 시계 주입(hidden-clock 금지·테스트 가능).

순수(네트워크·env 무관). order-path floor: 애매하면 **차단**(발주 안 함이 fail-safe).
"""
from __future__ import annotations

from collections import deque
from dataclasses import dataclass, field


@dataclass
class ChurnGuard:
    """멱등키 + per-symbol rate cap. now(epoch sec)를 호출자가 주입."""

    max_per_symbol: int = 3        # 윈도우당 심볼별 발주 상한
    window_sec: float = 60.0
    _sent: dict[str, deque] = field(default_factory=dict)      # symbol -> deque[epoch]
    _live_intents: set[str] = field(default_factory=set)       # in-flight 멱등키

    @staticmethod
    def intent_key(symbol: str, side: str, plan_id: str) -> str:
        return f"{symbol.upper()}|{side}|{plan_id}"

    def _prune(self, symbol: str, now: float) -> None:
        dq = self._sent.get(symbol)
        if dq is None:
            return
        while dq and now - dq[0] > self.window_sec:
            dq.popleft()

    def allow(self, symbol: str, side: str, plan_id: str, *, now: float) -> tuple[bool, str]:
        """발주 허용 판정. (allowed, reason). 차단이 기본 안전(fail-safe)."""
        sym = symbol.upper()
        key = self.intent_key(sym, side, plan_id)
        if key in self._live_intents:
            return False, "duplicate_intent_in_flight"
        self._prune(sym, now)
        dq = self._sent.get(sym)
        if dq is not None and len(dq) >= self.max_per_symbol:
            return False, f"rate_cap:{len(dq)}/{self.max_per_symbol}"
        return True, "ok"

    def mark_submitted(self, symbol: str, side: str, plan_id: str, *, now: float) -> None:
        """발주 실행 직전 호출 — 멱등키를 in-flight 로 잠그고 rate 창에 기록."""
        sym = symbol.upper()
        self._live_intents.add(self.intent_key(sym, side, plan_id))
        self._sent.setdefault(sym, deque()).append(now)

    def release_intent(self, symbol: str, side: str, plan_id: str) -> None:
        """주문이 terminal(체결/취소/거부/만료)에 도달하면 멱등키 해제(재계획 허용). rate 창은 유지
        (스톰 방어는 시간으로만 완화 — terminal 도달로 즉시 재발주 러시 금지)."""
        self._live_intents.discard(self.intent_key(symbol.upper(), side, plan_id))
