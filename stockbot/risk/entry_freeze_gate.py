"""New-entry gate with the entry-block ∧ exit-allow invariant (Phase 5D-2b-4).

The live loop must freeze NEW ENTRIES when anything is wrong, but must NEVER block
a protective EXIT — a kill switch (or any block) that also stopped exits would be
MORE dangerous than no kill switch, because it would trap a losing position with no
way out. This module makes that asymmetry explicit and unit-testable:

  * ENTRY is blocked by ANY of: kill switch active, symbol in the blocked union
    (OSM blocking + reconciler diverged + protective-manager blocked), or symbol
    held externally/manually (quarantine — the bot never trades a symbol it does
    not exclusively own).
  * EXIT is ALWAYS allowed. There is no condition under which this gate blocks an
    exit. (The blocking decision returns allowed=True for EXIT unconditionally.)

Pure: the loop snapshots kill_switch_active + the assembled symbol sets and passes
them in; this function does no I/O and holds no state, so the policy is trivially
testable and cannot drift from the live wiring.
"""
from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass
from enum import StrEnum


class GateAction(StrEnum):
    ENTRY = "entry"   # opening / adding exposure — gated
    EXIT = "exit"     # reducing / closing exposure / protective stop — NEVER gated


@dataclass(frozen=True)
class GateDecision:
    allowed: bool
    reasons: tuple[str, ...]   # why blocked (empty when allowed)

    def to_dict(self) -> dict[str, object]:
        return {"allowed": self.allowed, "reasons": list(self.reasons)}


def union_blocked_symbols(*symbol_sets: Iterable[str]) -> frozenset[str]:
    """Union the per-source blocked sets (reconciler/OSM, protective, external).

    Centralized so the loop cannot accidentally gate on one source alone — the
    same lesson as reconciler.symbols_blocked() being a union, extended here.
    """
    out: set[str] = set()
    for s in symbol_sets:
        out.update(x for x in s if x and x.strip())
    return frozenset(out)


def evaluate_gate(
    *,
    action: GateAction,
    symbol: str,
    kill_switch_active: bool,
    blocked_symbols: Iterable[str],
    external_symbols: Iterable[str] = (),
    entry_paused: bool = False,
) -> GateDecision:
    """Decide whether `action` on `symbol` is permitted.

    EXIT is unconditionally allowed (the safety invariant). ENTRY is blocked by
    kill switch, operator entry-pause, a blocked-union membership, or
    external/manual ownership.

    ``entry_paused`` (조작 레이어 B-2, 2026-07-19) = 운영자 진입 일시정지 — kill 과 별도
    사유("operator_entry_pause")로 기록해 측정(deny 원장)에서 kill 과 구분한다. 의미는 kill 의
    진입 축과 동일(신규 진입만 동결·EXIT/관리 무접촉)하나, 보호청산 의무·auto-trip 없이 운영자
    편의로 켜고 끄는 소프트 컨트롤이다. 상태 파일 계약·fail-safe 리더 = stockbot/risk/kill_switch.py
    (read_pause_active — 손상 시 보수적으로 paused 간주).
    """
    if action is GateAction.EXIT:
        # The one invariant that must never have an exception: exits are not gated.
        return GateDecision(allowed=True, reasons=())

    reasons: list[str] = []
    if kill_switch_active:
        reasons.append("kill_switch_active")
    if entry_paused:
        reasons.append("operator_entry_pause")
    if symbol in set(blocked_symbols):
        reasons.append("symbol_blocked")
    if symbol in set(external_symbols):
        reasons.append("external_position")
    return GateDecision(allowed=not reasons, reasons=tuple(reasons))
