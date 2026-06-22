"""External/orphan position classification (Phase 5D-2b-2, pure).

The bot reconciles ALL broker holdings, including positions it never opened
(operator's manual buys — the 빙그레 case). Those must be QUARANTINED: excluded
from autonomous trading AND, critically, from the naked-exit logic, so the bot
never auto-liquidates a position it did not open (the safety invariant recorded
in PHASES). This module is the pure classifier; the loop supplies the set of
bot-owned symbols (from OSM/position registry) and consumes the external set as
a quarantine input to the entry gate.

Scope: classifies holdings PRESENT at the broker (owned vs external). A symbol the
bot believes it owns but the balance does NOT show is a different mismatch
(expected-but-absent) and is the reconciler's job, not this classifier's.
"""
from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass
from enum import StrEnum

from v3_trader.execution.kis_order_records import Holding


class OwnershipStatus(StrEnum):
    BOT_OWNED = "bot_owned"   # opened by this bot -> may be autonomously managed
    EXTERNAL = "external"     # manual/external -> quarantined (never auto-managed/exited)


@dataclass(frozen=True)
class HoldingOwnership:
    symbol: str
    qty: int
    status: OwnershipStatus


@dataclass(frozen=True)
class OwnershipReport:
    """Classification of every broker holding into bot-owned vs external."""

    classifications: tuple[HoldingOwnership, ...]

    @property
    def external_symbols(self) -> frozenset[str]:
        """Quarantine set — fed to the entry gate; the bot must not trade/exit these."""
        return frozenset(c.symbol for c in self.classifications
                         if c.status is OwnershipStatus.EXTERNAL)

    @property
    def bot_owned_symbols(self) -> frozenset[str]:
        return frozenset(c.symbol for c in self.classifications
                         if c.status is OwnershipStatus.BOT_OWNED)

    def to_dict(self) -> dict[str, list[str]]:
        return {
            "bot_owned": sorted(self.bot_owned_symbols),
            "external": sorted(self.external_symbols),
        }


def classify_holdings(
    holdings: Iterable[Holding],
    bot_owned_symbols: Iterable[str],
) -> OwnershipReport:
    """Classify each present broker holding as bot-owned or external/quarantined.

    A holding whose symbol is NOT in the bot-owned set is external (manual) and
    quarantined — fail-safe direction: anything we cannot positively attribute to
    a bot-opened position is treated as external and left untouched, never
    auto-liquidated.
    """
    owned = {s.strip() for s in bot_owned_symbols if s and s.strip()}
    classifications: list[HoldingOwnership] = []
    for h in holdings:
        status = OwnershipStatus.BOT_OWNED if h.symbol in owned else OwnershipStatus.EXTERNAL
        classifications.append(HoldingOwnership(symbol=h.symbol, qty=h.qty, status=status))
    return OwnershipReport(classifications=tuple(classifications))
