"""Watcher output model + archetype enum."""
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

from v3_trader.entry.entry_decider import TriggerIntent


class Archetype(StrEnum):
    """How a candidate's primary playbook wants to be triggered."""

    BREAKOUT = "breakout"      # price must clear a level (orb_high / resistance / prior_high)
    RECLAIM = "reclaim"        # price reclaims a thin moving line (vwap) from below — tighter band
    PULLBACK = "pullback"      # buy a dip toward a support / gap-fill target


@dataclass(frozen=True)
class WatchResult:
    """Watcher verdict for one (candidate, snapshot) tick.

    `limit_price` is the pullback target and is only set for QUEUE /
    PULLBACK_LIMIT (the two intents EntryDecider requires a price for).
    `archetype`, `trigger_ref`, `ref_source` are provenance: which model fired,
    the level used, and which field that level came from.
    """

    intent: TriggerIntent
    limit_price: float | None
    archetype: Archetype | None
    trigger_ref: float | None
    ref_source: str  # e.g. "orb_high", "snapshot.vwap", "key_levels.vwap", "none"
