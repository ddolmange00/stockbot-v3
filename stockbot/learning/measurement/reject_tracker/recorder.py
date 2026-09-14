"""gate chain recorder (Phase 1-B P0, step 4).

펀넬이 한 종목을 통과시키며 게이트 결과를 누적 → reject 시 RejectRecord 생성.
손으로 outcome 튜플을 조립하면 순서·BLOCK 불변식 실수가 나므로 빌더로 강제.

short-circuit 모드: 첫 BLOCK에서 멈춘다(현 펀넬 거동). 이후 게이트는 build 시
NOT_EVALUATED로 채움 → downstream 불명이 정직하게 남는다.
evaluate-all(귀속 깨끗) 모드는 P4 정책 결정 후 확장(미결 정책에 맞춰 미리 짓지 않음).

순수(시계 주입 없음, reject_time은 build 호출자가 전달).
"""
from __future__ import annotations

from stockbot.learning.measurement.reject_tracker.models import (
    GATES_IN_ORDER,
    Gate,
    GateOutcome,
    GateResult,
    RejectRecord,
    UniverseBaseline,
)


class GateChainRecorder:
    """한 종목의 게이트 통과 기록기.

    사용: passed(g)/passed(g)/... → blocked(g, detail) → build(reject_time, ...).
    canonical 순서 위반·중복·BLOCK 후 추가 평가는 raise(배선 버그 표면화).
    """

    def __init__(
        self,
        symbol: str,
        market: str,
        scan_id: str,
        reference_price: float,
        *,
        archetype: str | None = None,
        tier_attempted: str | None = None,
        turnover_krw: float | None = None,
    ) -> None:
        self.symbol = symbol
        self.market = market
        self.scan_id = scan_id
        self.reference_price = reference_price
        self.archetype = archetype
        self.tier_attempted = tier_attempted
        # scan-time 거래대금(look-ahead-safe). build()가 RejectRecord에 영속 → forward verdict의
        # size-aware 왕복비용 denominator. 호출자(orchestrator)가 무효면 None 전달(무날조).
        self.turnover_krw = turnover_krw
        self._outcomes: list[GateOutcome] = []
        self._blocked: Gate | None = None

    @property
    def is_blocked(self) -> bool:
        return self._blocked is not None

    def _check_can_add(self, gate: Gate) -> None:
        if self._blocked is not None:
            raise ValueError(
                f"already blocked at {self._blocked.value}; short-circuit funnel stops"
            )
        seen = {o.gate for o in self._outcomes}
        if gate in seen:
            raise ValueError(f"gate {gate.value} already recorded")
        if self._outcomes and gate.order <= self._outcomes[-1].gate.order:
            raise ValueError(
                f"gate {gate.value} out of canonical order "
                f"(after {self._outcomes[-1].gate.value})"
            )

    def passed(self, gate: Gate, detail: str = "") -> GateChainRecorder:
        self._check_can_add(gate)
        self._outcomes.append(GateOutcome(gate, GateResult.PASS, detail))
        return self

    def blocked(self, gate: Gate, detail: str = "") -> GateChainRecorder:
        self._check_can_add(gate)
        self._outcomes.append(GateOutcome(gate, GateResult.BLOCK, detail))
        self._blocked = gate
        return self

    def update_archetype(self, archetype: str | None, tier_attempted: str | None = None) -> None:
        """분류 게이트 통과 후 아키타입/tier가 정해지면 채움(이전엔 None — 날조 금지)."""
        if archetype is not None:
            self.archetype = archetype
        if tier_attempted is not None:
            self.tier_attempted = tier_attempted

    def build(
        self,
        reject_time: str,
        *,
        soft_score_snapshot: dict[str, float] | None = None,
        reject_context: dict[str, str] | None = None,
        universe_baseline: UniverseBaseline | None = None,
    ) -> RejectRecord:
        """누적 결과 → RejectRecord. BLOCK 후 미평가 게이트는 NOT_EVALUATED로 채움."""
        if self._blocked is None:
            raise ValueError("cannot build RejectRecord: no gate blocked (not a reject)")
        seen = {o.gate for o in self._outcomes}
        outcomes = list(self._outcomes)
        for g in GATES_IN_ORDER:
            if g not in seen:
                outcomes.append(GateOutcome(g, GateResult.NOT_EVALUATED))
        # canonical 순서로 정렬(NOT_EVALUATED를 끝에 붙였으므로 재정렬)
        outcomes.sort(key=lambda o: o.gate.order)
        return RejectRecord(
            symbol=self.symbol,
            market=self.market,
            reject_time=reject_time,
            scan_id=self.scan_id,
            reference_price=self.reference_price,
            blocked_gate=self._blocked,
            gate_outcomes=tuple(outcomes),
            soft_score_snapshot=soft_score_snapshot or {},
            reject_context=reject_context or {},
            archetype=self.archetype,
            tier_attempted=self.tier_attempted,
            universe_baseline=universe_baseline,
            turnover_krw=self.turnover_krw,
        )
