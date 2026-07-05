"""LoopParams -- surviving config of the retired Phase-5A paper ``TradingLoop`` (Gen1).

The Gen1 ``TradingLoop`` orchestrator + its ``EventLogWriter`` event-log sink were live-dead
(never instantiated in production — the live trader is ``engine.orchestration.runtime.order_loop``)
and retired in D6 (2026-06-29 — now flow/10_exit_attribution/plan.md). The learning loop now records via Gen2
``trade_events.jsonl`` (TradeJournalSink / ShadowBook → build_closed_trades).

``LoopParams`` survives because the live ``order_loop`` still imports it for its neutral
risk-input stand-ins (no live producer this slice). Kept here (stable import path
``engine.orchestration.orchestrator.LoopParams``) rather than moved, to avoid churning the
order-path import.
"""
from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class LoopParams:
    """Neutral stand-ins for risk inputs with no live producer this slice.

    These only ever ADD a soft penalty (a downsize) or, for spread, BLOCK conservatively --
    none can fabricate a PASS that manufactures an entry. Tier is NOT a param (audit 2026-06-10
    M4 parity): the loop derives it per candidate from market_cap_krw exactly like the live order
    loop — shadow-first gating needs the loop to size the way live would, or shadow performance is
    unrepresentative.
    """

    neutral_sector_score: float = 50.0   # no sector feed -> neutral; soft penalty only
    missing_spread_pct: float = 999.0     # absent/crossed book -> spread_too_wide block


__all__ = ["LoopParams"]
