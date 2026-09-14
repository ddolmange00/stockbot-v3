"""adapters 패키지 공유 헬퍼(NOT_EVALUATED/EVALUATED_FALSE 정직상태 + breakout/context vote 빌더).

2026-06-14 god-file 분할 시 추출 — package-private(소비처 미import). 동작 불변.
"""
from __future__ import annotations

import math

from stockbot.shared.contracts.scanner_models import SpecialistVote

# L-4 차트패턴 measured-move 목표가 네임스페이스 키(2026-07-07). plain support/resistance 와 격리
# (검수 F1) — ranker 가 min 병합·트레이더 판정 무접촉·T-1/T-2 목표 산출기 원료. 문자열 SSOT.
PATTERN_TARGET_KEY = "pattern_target"


def _measured_move_target(breakout_point: float, pattern_height: float) -> float | None:
    """돌파형 차트패턴 measured-move 1차 목표가 = 돌파점 + 패턴 형성 폭(research/03 E2 §3-2 공식).

    돌파점·패턴높이 둘 다 확정봉 geometry(detector 산출·look-ahead-safe). 반환 규칙:
    ①둘 다 finite>0 이 아니면 None(honest — degenerate geometry) ②pattern_height<=0 이면 None
    (폭 없는 패턴은 목표 없음) ③target = breakout_point + pattern_height 는 항상 > breakout_point
    (height>0 보장) 이라 "목표 <= 돌파점" 무방출 규율 자동 충족. finite>0 만 반환."""
    if not (math.isfinite(breakout_point) and breakout_point > 0):
        return None
    if not (math.isfinite(pattern_height) and pattern_height > 0):
        return None
    target = breakout_point + pattern_height
    if not (math.isfinite(target) and target > 0):
        return None
    return target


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
    resistance: float, support: float, pattern_target: float | None = None,
) -> SpecialistVote:
    """Shared mapping for breakout-class chart patterns: DETECTED (confirmed break) or NEAR (forming,
    watcher tracks the break) both surface the levels + the DETECTED/NEAR_BREAKOUT tag (which grants
    SWING_BREAKOUT via the ranker's matrix reconstruction — SL1b, adapters no longer stamp playbooks)
    + activation (level_respect + rvol_confirm); neither → EVALUATED_FALSE. family_scores empty.

    ``pattern_target`` (L-4, optional) = measured-move 1차 목표가(돌파점+패턴폭). finite>0 이면
    **네임스페이스 키** ``pattern_target`` 로 방출(plain S/R 무접촉·검수 F1) — DETECTED/NEAR 둘 다
    (돌파점·패턴폭은 확정봉 geometry 라 near 여도 목표는 확정). None=무방출(honest)."""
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
    if pattern_target is not None and pattern_target > 0:
        key_levels[PATTERN_TARGET_KEY] = pattern_target
    return SpecialistVote(
        engine_name=engine_name,
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: 진입권한은 랭커가 태그 재구성→매트릭스 grant 로 부여(어댑터 stamp 폐기)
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
