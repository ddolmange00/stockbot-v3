"""Family score aggregation — NOT a simple average.

Rule: each family score = MAX across all specialist votes for that family.
Risk score semantics: specialists report "risk level" (higher = riskier).
After aggregation, risk is inverted so higher score = better (safer).
All 8 family scores are directionally consistent: higher = better.
"""
from __future__ import annotations

from common.contracts.candidate_schema import EngineFamilyScores
from v3_discord.scanner.models import ScoredCandidate

_FAMILIES = frozenset({"liquidity", "volume", "trend", "level", "event", "regime", "risk", "playbook"})


def aggregate(candidate: ScoredCandidate) -> EngineFamilyScores:
    """Take max per family across specialist votes, then invert risk."""
    scores: dict[str, float] = dict.fromkeys(_FAMILIES, 0.0)

    for vote in candidate.specialist_votes:
        for family, score in vote.family_scores.items():
            if family in _FAMILIES:
                scores[family] = max(scores[family], float(score))

    # Risk inversion: specialist sets risk=80 meaning "high risk"
    # We store 20 ("low safety") so higher always means better for ranking.
    scores["risk"] = 100.0 - scores["risk"]

    return EngineFamilyScores(
        liquidity=round(scores["liquidity"], 2),
        volume=round(scores["volume"], 2),
        trend=round(scores["trend"], 2),
        level=round(scores["level"], 2),
        event=round(scores["event"], 2),
        regime=round(scores["regime"], 2),
        risk=round(scores["risk"], 2),
        playbook=round(scores["playbook"], 2),
    )
