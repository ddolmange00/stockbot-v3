"""adapters 패키지 공유 헬퍼(NOT_EVALUATED/EVALUATED_FALSE 정직상태 + breakout/context vote 빌더).

2026-06-14 god-file 분할 시 추출 — package-private(소비처 미import). 동작 불변.
"""
from __future__ import annotations

from engine.shared.contracts.scanner_models import SpecialistVote


def _not_evaluated(engine_name: str, prefix: str, reason: str) -> SpecialistVote:
    return SpecialistVote(
        engine_name=engine_name,
        family_scores={},
        votes=[f"{prefix}_NOT_EVALUATED:{reason}"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _evaluated_false(engine_name: str, prefix: str) -> SpecialistVote:
    return SpecialistVote(
        engine_name=engine_name,
        family_scores={},
        votes=[f"{prefix}_EVALUATED_FALSE"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _breakout_vote(
    engine_name: str, tag: str, *, detected: bool, near: bool,
    resistance: float, support: float,
) -> SpecialistVote:
    """Shared mapping for breakout-class chart patterns: DETECTED (confirmed break) or NEAR (forming,
    watcher tracks the break) both surface the levels + SWING_BREAKOUT playbook (level_respect +
    rvol_confirm); neither → EVALUATED_FALSE. family_scores empty (measure-first, 원칙 G)."""
    if detected:
        votes = [f"{tag}_DETECTED"]
    elif near:
        votes = [f"{tag}_NEAR_BREAKOUT"]
    else:
        return _evaluated_false(engine_name, tag)
    key_levels: dict[str, float] = {}
    if resistance > 0:
        key_levels["resistance"] = resistance
    if support > 0:
        key_levels["support"] = support
    return SpecialistVote(
        engine_name=engine_name,
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["SWING_BREAKOUT"],
    )


def _context_vote(
    engine_name: str, votes: list[str], *, resistance: float = 0.0, support: float = 0.0,
) -> SpecialistVote:
    """Measurement-only vote for CONTEXT patterns (bearish-risk topping patterns + channels): emit
    the tag + levels but NO playbook/activation. A bearish topping pattern is a long-AVOID / measure
    signal in a long-only book — whether to suppress a long (or, later, feed a short) is decided
    downstream after forward-verdict measurement (원칙 G), never an entry claim here."""
    key_levels: dict[str, float] = {}
    if resistance > 0:
        key_levels["resistance"] = resistance
    if support > 0:
        key_levels["support"] = support
    return SpecialistVote(
        engine_name=engine_name, family_scores={}, votes=votes, key_levels=key_levels,
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
