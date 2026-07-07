"""Strategy catalog — the ONE place a strategy identity is declared (배선 ① 화이트리스트 파생 붕괴).

WHY THIS EXISTS
Before this, the playbook vocabulary lived in parallel hand-maintained whitelists that had to be
edited in lockstep whenever a strategy was added or its producer changed:
  • candidate_schema.PLAYBOOK_ORDER / PLAYBOOKS (deterministic sort contract + vocabulary)
  • candidate_ranker._RANKER_GRANTED_PLAYBOOKS (which playbooks the cross-vote ranker may grant)
A missed edit in any one silently diverges the vocabulary. This module makes the playbook vocabulary
and its producer partition a single DECLARATIVE source: one row per strategy identity, in canonical
PLAYBOOK_ORDER order, each row listing its playbook(s) and WHO produces the entry authority
("engine" = a chart-detector engine stamps it, "ranker" = the post-merge cross-vote gate grants it).
The whitelists above are DERIVED from this catalog (byte-identical to the prior literals).

LAYER
This is a contracts-layer, DATA-ONLY module — it holds NO policy (manage/stop/sizing all live in
engine.strategy.strategy_spec). The base layer (engine.shared.contracts) must not import
engine.strategy, so the catalog carries only identity + vocabulary, and strategy_spec draws its
identity vocabulary from here (no duplication). strategy_spec adds the POLICY fields per row.

WHAT IS *NOT* DERIVED HERE (honest scope, 원칙 A/E)
  • engine_registry per-engine ``emits_playbooks``: genuinely per-DETECTOR metadata — 16 distinct
    chart engines all stamp SWING_BREAKOUT. The catalog cannot enumerate engines (one strategy ↔ many
    engines). What IS derived is the cross-check: the engine-emitted playbook VOCABULARY (union) must
    equal the catalog's engine-producer playbooks (= all playbooks minus ranker-granted). The exact
    per-engine wiring stays declared in engine_registry (its own drift guards pin it).
  • strategy_spec._STOP_SOURCES: a VALIDATION whitelist (allowed field names), not a usage set —
    deriving it from usage would be a tautology that kills its fail-loud guard. It stays vocabulary.
  • test_entry_authority_firewall pins: an intentional SAFETY BRAKE (entry-authority grant = a
    deliberate same-commit edit). They stay explicit LITERALS and only ASSERT agreement with the
    catalog — deriving them would make the brake a tautology (grant would always "match").
"""
from __future__ import annotations

from dataclasses import dataclass

__all__ = [
    "STRATEGY_CATALOG",
    "StrategyCatalogRow",
    "derive_engine_producer_playbooks",
    "derive_playbook_order",
    "derive_playbooks",
    "derive_ranker_granted_playbooks",
]

# Who grants a playbook's entry authority. "engine" = a chart-detector EngineSpec stamps it on
# detection (allowed_playbooks). "ranker" = the post-merge cross-vote composite gate grants it
# (a per-candidate engine vote cannot see the news/catalyst votes; only the ranker can — S08).
_PRODUCERS = frozenset({"engine", "ranker"})


@dataclass(frozen=True)
class StrategyCatalogRow:
    """One strategy identity: the playbook(s) it owns and who produces the entry authority.

    ``playbooks`` MUST be in canonical order (they flatten into PLAYBOOK_ORDER). Each playbook is
    owned by exactly one strategy (uniqueness enforced by the import guard below and mirrored by
    strategy_spec._BY_PLAYBOOK).
    """

    strategy_id: str
    playbooks: tuple[str, ...]
    producer: str  # ∈ _PRODUCERS

    def __post_init__(self) -> None:
        if not self.strategy_id.strip():
            raise ValueError("StrategyCatalogRow.strategy_id must be non-empty")
        if not self.playbooks:
            raise ValueError(f"StrategyCatalogRow {self.strategy_id}: playbooks must be non-empty")
        if self.producer not in _PRODUCERS:
            raise ValueError(
                f"StrategyCatalogRow {self.strategy_id}: producer {self.producer!r} "
                f"not in {sorted(_PRODUCERS)}"
            )


# Declared in canonical PLAYBOOK_ORDER order (intraday-first → swing → event/gap → continuation last)
# so flattening ``playbooks`` reproduces the legacy PLAYBOOK_ORDER tuple byte-identically. Adding a
# strategy = adding ONE row here (+ its policy row in strategy_spec + the firewall pin if it grants a
# new entry authority) — the vocabulary whitelists then re-derive automatically.
STRATEGY_CATALOG: tuple[StrategyCatalogRow, ...] = (
    StrategyCatalogRow("S01_orb", ("INTRADAY_ORB",), "engine"),
    StrategyCatalogRow("S02_vwap_reclaim", ("INTRADAY_VWAP_RECLAIM",), "engine"),
    StrategyCatalogRow("S03d_pullback_day", ("INTRADAY_PULLBACK_RETEST",), "engine"),
    StrategyCatalogRow("S05_momentum_chase", ("INTRADAY_MOMENTUM_CHASE",), "engine"),
    StrategyCatalogRow("S04_swing_breakout", ("SWING_BREAKOUT",), "engine"),
    StrategyCatalogRow("S03s_pullback_swing", ("SWING_PULLBACK_BUY",), "engine"),
    StrategyCatalogRow("S06_trend_follow", ("SWING_TREND_FOLLOW",), "engine"),
    StrategyCatalogRow("S07_gap_fill", ("EVENT_GAP_FILL",), "engine"),
    # EVENT_CONTINUATION is granted by the ranker cross-vote gate, not a single engine (S08).
    StrategyCatalogRow("S08_event_continuation", ("EVENT_CONTINUATION",), "ranker"),
)

# Import-time uniqueness guard (playbook → exactly one strategy). A duplicate playbook across rows
# would make the derived PLAYBOOK_ORDER ambiguous and desync the strategy_spec._BY_PLAYBOOK map.
_seen_playbook: dict[str, str] = {}
for _row in STRATEGY_CATALOG:
    for _pb in _row.playbooks:
        if _pb in _seen_playbook:
            raise ValueError(
                f"playbook {_pb!r} declared in two catalog rows "
                f"({_seen_playbook[_pb]}, {_row.strategy_id})"
            )
        _seen_playbook[_pb] = _row.strategy_id


def derive_playbook_order() -> tuple[str, ...]:
    """Canonical PLAYBOOK_ORDER = catalog rows' playbooks flattened in declaration order.

    This is the single deterministic-sort contract source (ranker sorts allowed_playbooks by it).
    """
    return tuple(pb for row in STRATEGY_CATALOG for pb in row.playbooks)


def derive_playbooks() -> frozenset[str]:
    """The playbook vocabulary (schema whitelist) = frozenset of the canonical order."""
    return frozenset(derive_playbook_order())


def derive_ranker_granted_playbooks() -> frozenset[str]:
    """Playbooks whose entry authority is granted by the ranker cross-vote gate (producer=="ranker")."""
    return frozenset(
        pb for row in STRATEGY_CATALOG if row.producer == "ranker" for pb in row.playbooks
    )


def derive_engine_producer_playbooks() -> frozenset[str]:
    """Playbooks stamped by chart-detector engines (producer=="engine").

    The union of engine_registry ``emits_playbooks`` MUST equal this (a cross-check pinned by
    test_entry_authority_firewall) — engines declare per-detector wiring independently, so this is a
    real agreement check, not a tautology.
    """
    return frozenset(
        pb for row in STRATEGY_CATALOG if row.producer == "engine" for pb in row.playbooks
    )
