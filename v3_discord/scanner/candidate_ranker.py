"""Rank scored candidates by weighted context_score."""
from __future__ import annotations

from common.contracts.candidate_schema import EngineFamilyScores
from v3_discord.scanner.family_score_aggregator import aggregate
from v3_discord.scanner.models import RankedCandidate, ScoredCandidate

# Weights for overall context_score (must sum to 1.0)
# Quant Researcher confirmed: volume/level are highest-signal for KR intraday
_CONTEXT_WEIGHTS: dict[str, float] = {
    "liquidity": 0.15,
    "volume": 0.20,
    "trend": 0.15,
    "level": 0.20,
    "event": 0.10,
    "regime": 0.10,
    "risk": 0.05,
    "playbook": 0.05,
}

_INTRADAY_WEIGHTS: dict[str, float] = {
    "liquidity": 0.15,
    "volume": 0.25,
    "trend": 0.20,
    "level": 0.15,
    "event": 0.10,
    "regime": 0.10,
    "risk": 0.03,
    "playbook": 0.02,
}

_SWING_WEIGHTS: dict[str, float] = {
    "liquidity": 0.15,
    "volume": 0.10,
    "trend": 0.25,
    "level": 0.25,
    "event": 0.05,
    "regime": 0.10,
    "risk": 0.05,
    "playbook": 0.05,
}


def rank(candidates: list[ScoredCandidate], top_n: int | None = None) -> list[RankedCandidate]:
    """Compute context_scores, sort descending, assign ranks 1..N."""
    ranked = [_build_ranked(c) for c in candidates]
    ranked.sort(key=lambda r: r.context_score, reverse=True)
    for i, r in enumerate(ranked):
        r.rank = i + 1
    if top_n is not None:
        ranked = ranked[:top_n]
    return ranked


def _build_ranked(candidate: ScoredCandidate) -> RankedCandidate:
    family_scores = aggregate(candidate)
    context_score = _weighted(family_scores, _CONTEXT_WEIGHTS)
    intraday_score = _weighted(family_scores, _INTRADAY_WEIGHTS)
    swing_score = _weighted(family_scores, _SWING_WEIGHTS)

    votes: list[str] = []
    key_levels: dict[str, float] = {}
    activation_conditions: list[str] = []
    risk_flags: list[str] = []
    allowed_playbooks: list[str] = []

    for vote in candidate.specialist_votes:
        votes.extend(vote.votes)
        key_levels.update(vote.key_levels)
        for c in vote.activation_conditions:
            if c not in activation_conditions:
                activation_conditions.append(c)
        for f in vote.risk_flags:
            if f not in risk_flags:
                risk_flags.append(f)
        for p in vote.allowed_playbooks:
            if p not in allowed_playbooks:
                allowed_playbooks.append(p)

    return RankedCandidate(
        scored=candidate,
        rank=0,  # assigned after sort
        context_score=round(context_score, 2),
        intraday_potential_score=round(intraday_score, 2),
        swing_context_score=round(swing_score, 2),
        engine_family_scores=family_scores.to_dict(),
        engine_votes=list(dict.fromkeys(votes)),
        key_levels=key_levels,
        activation_conditions=activation_conditions,
        risk_flags=risk_flags,
        allowed_playbooks=allowed_playbooks,
    )


def _weighted(fs: EngineFamilyScores, weights: dict[str, float]) -> float:
    scores = fs.to_dict()
    return sum(scores[family] * weight for family, weight in weights.items())
