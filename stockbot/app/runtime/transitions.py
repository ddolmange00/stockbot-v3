"""PURE position-transition detection for the trader loops (P1-3 / R7-D1 operational visibility).

Extracted from ``order_loop`` so BOTH the order loop (live/paper) and the observe loop (shadow)
diff their managed-position set before vs after a tick and surface the same discrete calm
transitions (진입/청산/부분청산/추가매수/상태변화) to Telegram — without duplicating the diff logic
or crossing the discord↔trader process boundary (this is an engine/ leaf; both loops import it).

Behaviour is IDENTICAL to the former ``order_loop._detect_transitions`` / ``_state_label`` (the order
loop now imports these under the same private names), so the order path stays byte-for-byte the same.
Observational only — these functions NEVER mutate the managed set / ledger / orders; they read a
post-tick ``managed`` mapping against a ``prev`` snapshot taken BEFORE the tick.
"""
from __future__ import annotations

from stockbot.position.models import Position


def state_label(state: object) -> str:
    """Best-effort string for a PositionState (StrEnum ``.value`` or its ``str``). Pure, never raises."""
    return getattr(state, "value", None) or str(state)


def detect_transitions(
    prev: dict[str, tuple[int, str]], managed: dict[str, Position]
) -> list[str]:
    """PURE diff of the managed set (before vs after a tick) → calm transition lines (P1-3).

    OBSERVATIONAL ONLY — never mutates managed / ledger / orders; reads the post-tick ``managed``
    against a ``prev`` snapshot mapping ``symbol -> (qty_open, state_label)`` taken BEFORE the tick.
    Emits, per symbol, only on a DISCRETE transition (a calm tick yields []):
      - 진입(build):    appeared in managed (a fill built a new Position)
      - 청산(full):     disappeared from managed (closed / popped)
      - 부분청산:        qty_open decreased but is still > 0 (scale-out / TP)
      - 추가매수(grow):  qty_open increased (불타기 — a same-symbol add filled)
      - 상태 변화:       PositionState changed (BE move / TP1 lock / trail start)
    A real TP1 fill (qty_open decreases AND state→TP1_LOCKED in one tick) emits BOTH a 부분청산 and a
    상태 변화 line — intentional, the two facts are distinct.

    Keyed on the discrete STATE, NOT the raw ``current_stop`` value: a trailing stop ratchets up
    every tick price makes a new high, so a raw-stop diff would push a Telegram message each tick of
    a rally (spam + a 4s-timeout block per push). The meaningful stop moves (breakeven / TP1 lock /
    trail-arm) are state changes, so those are surfaced while the continuous ratchet stays silent —
    matching the operator's "전이 즉시만 (calm=조용)" policy.
    """
    lines: list[str] = []
    for sym, p in managed.items():
        if sym not in prev:
            lines.append(
                f"🟢 진입 체결: {sym} {p.qty_open}주 @ {p.entry_price:.0f} (스톱 {p.current_stop:.0f})"
            )
            continue
        old_qty, old_state = prev[sym]
        if p.qty_open < old_qty:
            lines.append(
                f"📉 부분 청산: {sym} {old_qty}→{p.qty_open}주 잔여 (스톱 {p.current_stop:.0f})"
            )
        elif p.qty_open > old_qty:
            # GROW / 불타기 (a same-symbol add filled, qty_open increased; profit-only per the
            # position rules). A genuine position change the operator should see — surfaced too.
            lines.append(
                f"📈 추가 매수(불타기): {sym} {old_qty}→{p.qty_open}주 (스톱 {p.current_stop:.0f})"
            )
        new_state = state_label(p.state)
        if new_state != old_state:
            lines.append(
                f"🔁 상태 변화: {sym} {old_state}→{new_state} (스톱 {p.current_stop:.0f})"
            )
    for sym in prev:
        if sym not in managed:
            lines.append(f"🔴 청산 완료: {sym}")
    return lines
