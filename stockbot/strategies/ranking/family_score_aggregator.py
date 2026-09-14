"""Family score aggregation — NOT a simple average.

Rule: each family score = MAX across all specialist votes for that family.
Risk score semantics: specialists report "risk level" (higher = riskier).
After aggregation, risk is inverted so higher score = better (safer).
All 8 family scores are directionally consistent: higher = better.
"""
from __future__ import annotations

import math

from stockbot.shared.contracts.candidate_schema import EngineFamilyScores
from stockbot.shared.contracts.scanner_models import ScoredCandidate

_FAMILIES = frozenset({"liquidity", "volume", "trend", "level", "event", "regime", "risk", "playbook"})


def aggregate(candidate: ScoredCandidate) -> EngineFamilyScores:
    """Take max per family across specialist votes, then invert risk (only if measured).

    risk 미측정(어떤 vote도 risk를 안 냄)이면 100으로 뒤집지 않는다 — 측정 안 된 안전성을
    만점으로 날조 금지(§6.7, Codex). risk vote가 있을 때만 100-x invert, 없으면 0 유지
    (="측정된 안전성 신호 없음"). 현재 family_scores는 전부 랭킹에서 제외되고(scout_score 기반),
    이 값은 emit·미래 calibration 용도.
    """
    scores: dict[str, float] = dict.fromkeys(_FAMILIES, 0.0)
    risk_measured = False

    for vote in candidate.specialist_votes:
        for family, score in vote.family_scores.items():
            # None/비유한 점수는 skip(float(None)=TypeError crash 차단·측정 없음=0 유지, 원칙 D).
            if family not in _FAMILIES or score is None:
                continue
            value = float(score)
            if not math.isfinite(value):
                continue
            scores[family] = max(scores[family], value)
            if family == "risk":
                risk_measured = True

    if risk_measured:
        scores["risk"] = 100.0 - scores["risk"]

    # 방어적 clamp: 엔진이 [0,100] 밖 raw 점수를 내도 family 축을 벗어나지 않게(risk invert 후 포함).
    for family in _FAMILIES:
        scores[family] = min(100.0, max(0.0, scores[family]))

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
