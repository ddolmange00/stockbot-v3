"""Rank scored candidates by the measured scout signal (Stage-1 정직 측정 모드).

랭킹 근거 = `selection_policy=scout_score_v0` = scout_score(RVOL + 레벨 근접, **실측 입력**).
**매직넘버 family weight 가중합(_CONTEXT_WEIGHTS curve-fit)은 폐기**(docs L5 명령 + §6.7):
그 가중합은 (a)미구현 엔진이 날조한 family_scores + (b)검증 안 된 curve-fit 가중치 → 랭킹과
reject_tracker rank_quota 측정을 동시 오염시켰다. Stage-1은 family_scores를 랭킹에서 완전 배제
하고 측정된 scout_score로만 정렬한다. family_scores는 emit은 하되(미래 calibration 데이터·schema
필드) 순서에 영향 없음. Stage-2(reject_tracker forward verdict → A-2-8)에서 측정된 edge로만
가중치를 재도입한다.

scout_score의 0.5/0.5·RVOL cap 10x·level 2ATR도 magic이지만 입력이 실측이라 "alpha score"가
아닌 **selection_policy v0**로 기록한다(config화·calibration 대상, cheap_scout_runner).
"""
from __future__ import annotations

from v3_discord.scanner.activation_policy import merge_activation_conditions
from v3_discord.scanner.family_score_aggregator import aggregate
from v3_discord.scanner.models import RankedCandidate, ScoredCandidate

# 랭킹 selection policy 식별자(측정 메타 — "검증된 alpha" 아님, 측정 후 교체 대상).
SELECTION_POLICY = "scout_score_v0"


def rank(candidates: list[ScoredCandidate], top_n: int | None = None) -> list[RankedCandidate]:
    """scout_score 내림차순 정렬, rank 1..N 부여(측정된 실신호 기반, 매직 가중합 폐기)."""
    ranked = [_build_ranked(c) for c in candidates]
    # tie-break: scout_score 동률이면 symbol로 결정론(측정 재현성).
    ranked.sort(key=lambda r: (-r.context_score, r.scored.classified.scout.symbol))
    for i, r in enumerate(ranked):
        r.rank = i + 1
    if top_n is not None:
        ranked = ranked[:top_n]
    return ranked


def _build_ranked(candidate: ScoredCandidate) -> RankedCandidate:
    family_scores = aggregate(candidate)  # emit·calibration 용도(랭킹 미사용)
    # 랭킹·schema score 3필드 전부 측정된 scout_score(intraday/swing 분별자 미측정 → 동일값,
    # 정직. schema v2에서 nullable/selection_score 분리는 별도).
    scout_score = candidate.classified.scout.scout_score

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

    # SCAN-7: vote 합집합에 archetype별 baseline activation 조건 병합(universal spread_ok/
    # kospi_trend_ok + candidate_type/playbook별). 패턴 미검출 candidate도 candidate_type에 맞는
    # 트레이더 진입 게이트(예: INTRADAY_MOMENTUM→rvol_confirm)를 갖게 보장. mean-reversion은
    # rvol_confirm 미요구(activation_policy 참조). 책임경계 A: recall 무영향(트레이더 게이트).
    activation_conditions = merge_activation_conditions(
        activation_conditions,
        candidate.classified.candidate_types,
        allowed_playbooks,
    )

    return RankedCandidate(
        scored=candidate,
        rank=0,  # assigned after sort
        context_score=round(scout_score, 2),
        intraday_potential_score=round(scout_score, 2),
        swing_context_score=round(scout_score, 2),
        engine_family_scores=family_scores.to_dict(),
        engine_votes=list(dict.fromkeys(votes)),
        key_levels=key_levels,
        activation_conditions=activation_conditions,
        risk_flags=risk_flags,
        allowed_playbooks=allowed_playbooks,
    )
