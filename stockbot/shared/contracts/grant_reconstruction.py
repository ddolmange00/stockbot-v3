"""Trader-side playbook-grant reconstruction (배선 ②-s2, 2026-07-08 — measurement-only).

TARGET ARCHITECTURE (owner): scanner = OBSERVATION producer, trader = the JUDGE. Today the scanner
判定s each playbook grant and carries it in the candidate file (``allowed_playbooks``); the trader
merely consumes it. This slice lets the trader INDEPENDENTLY re-derive the grant from the candidate's
carried evidence (``engine_votes``) — the FIRST half of moving judgment trader-side.

WHY THIS IS FAITHFUL (no 이원화 / no bar-gate re-implementation)
An ``engine``-producer strategy encodes its ENTIRE detection gate (every threshold, every bar-level
condition) INTO a single presence vote-tag: the scanner only stamps e.g. ``INTRADAY_ORB_RANGE`` /
``MOMENTUM_52W_BREAKOUT_DETECTED`` when the full gate passed, and it stamps the playbook in the SAME
branch. So "tag ∈ engine_votes" is a byte-faithful, deterministic proxy for "the scanner granted this
playbook" — the reconstruction re-applies NO threshold and re-runs NO bar computation (tag CONSUMPTION,
the principle the slice mandates). The declarative tag↔playbook map lives in strategy_catalog
(``derive_grant_trigger_map``), sourced 1:1 from the emit code.

HONEST UNRECONSTRUCTABLE (원칙 A/E)
EVENT_CONTINUATION is granted by the ranker's cross-vote COMPOSITE gate (multi-tag ∧ a policy age
threshold), not a single carried tag. Reconstructing it would re-implement the ranker gate (이원화), so
it is classified UNRECONSTRUCTABLE (``derive_unreconstructable_playbooks``) and excluded from the
divergence comparison rather than approximated. If the candidate's file grant carries an
unreconstructable playbook, that is reported on a SEPARATE axis (never counted as a divergence).

THIS MODULE IS PURE + MEASUREMENT-ONLY. It never changes what the trader consumes — the file grant
(``candidate.allowed_playbooks``) remains authoritative for entry. The cutover (reconstruction becomes
authoritative) is a separate slice, gated on observing divergence == 0 in shadow.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.shared.contracts.candidate_schema import PLAYBOOK_ORDER, CandidateItem
from stockbot.shared.contracts.strategy_catalog import (
    derive_grant_trigger_map,
    derive_unreconstructable_playbooks,
)

__all__ = [
    "GrantComparison",
    "GrantReconstruction",
    "compare_grants",
    "reconstruct_grants",
]

# Cached derivations (the catalog is import-time constant — recomputing per candidate is waste).
_GRANT_TRIGGER_MAP: dict[str, tuple[str, ...]] = derive_grant_trigger_map()
_UNRECONSTRUCTABLE: frozenset[str] = derive_unreconstructable_playbooks()
_ORDER_INDEX: dict[str, int] = {pb: i for i, pb in enumerate(PLAYBOOK_ORDER)}


@dataclass(frozen=True)
class GrantReconstruction:
    """The trader-side independent re-derivation of a candidate's playbook grants.

    ``grants`` — playbooks re-derived from carried tags, in canonical PLAYBOOK_ORDER (deterministic;
    independent of ``engine_votes`` order). Only RECONSTRUCTABLE playbooks can appear here.
    ``unreconstructable`` — playbooks the candidate's FILE grant carries that this reconstruction
    cannot judge (ranker composite). Reported so divergence excludes them honestly, never fabricated.
    """

    grants: tuple[str, ...]
    unreconstructable: tuple[str, ...]


def reconstruct_grants(candidate: CandidateItem) -> GrantReconstruction:
    """Re-derive the playbook grants from a candidate's carried evidence (pure, deterministic).

    A reconstructable playbook is granted iff ANY of its grant-trigger tags appears in the
    candidate's ``engine_votes``. Output is sorted by PLAYBOOK_ORDER (vote order does not matter).
    Any unreconstructable playbook the file grant carries is surfaced separately (not judged here).
    """
    votes = set(candidate.engine_votes)
    grants = [
        pb
        for pb, tags in _GRANT_TRIGGER_MAP.items()
        if any(tag in votes for tag in tags)
    ]
    grants.sort(key=lambda pb: _ORDER_INDEX[pb])
    # File grant may carry an unreconstructable playbook (EVENT_CONTINUATION). Surface it so the
    # divergence comparison excludes it rather than counting a false divergence. Deterministic order.
    unreconstructable = sorted(
        (pb for pb in candidate.allowed_playbooks if pb in _UNRECONSTRUCTABLE),
        key=lambda pb: _ORDER_INDEX.get(pb, len(PLAYBOOK_ORDER)),
    )
    return GrantReconstruction(grants=tuple(grants), unreconstructable=tuple(unreconstructable))


@dataclass(frozen=True)
class GrantComparison:
    """One candidate's reconstruct-vs-file grant comparison (measurement-only).

    ``agree`` — the reconstructed grant set EQUALS the file grant set, AFTER excluding
    unreconstructable playbooks from BOTH sides (the reconstruction cannot judge those, so they are
    never a divergence). ``missing_in_reconstruction`` = file granted it but reconstruction did not;
    ``extra_in_reconstruction`` = reconstruction granted it but the file did not. Both are the honest
    (non-unreconstructable) symmetric difference, in canonical order.
    """

    agree: bool
    missing_in_reconstruction: tuple[str, ...]
    extra_in_reconstruction: tuple[str, ...]
    unreconstructable: tuple[str, ...]


def compare_grants(candidate: CandidateItem) -> GrantComparison:
    """Compare the trader-side reconstruction against the candidate's file grant (measurement-only).

    Excludes unreconstructable playbooks from both the file grant and the reconstruction before
    diffing (they are reported on their own axis, never a divergence). Deterministic + pure.
    """
    recon = reconstruct_grants(candidate)
    recon_set = set(recon.grants)
    # File grant minus the playbooks the reconstruction structurally cannot judge.
    file_reconstructable = {
        pb for pb in candidate.allowed_playbooks if pb not in _UNRECONSTRUCTABLE
    }
    missing = sorted(
        file_reconstructable - recon_set, key=lambda pb: _ORDER_INDEX.get(pb, len(PLAYBOOK_ORDER))
    )
    extra = sorted(
        recon_set - file_reconstructable, key=lambda pb: _ORDER_INDEX.get(pb, len(PLAYBOOK_ORDER))
    )
    return GrantComparison(
        agree=not missing and not extra,
        missing_in_reconstruction=tuple(missing),
        extra_in_reconstruction=tuple(extra),
        unreconstructable=recon.unreconstructable,
    )
