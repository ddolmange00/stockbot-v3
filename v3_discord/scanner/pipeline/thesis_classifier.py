"""Thesis classifier — 후보의 기술 패턴/플레이북/votes에서 "매매 논리 메타"를 결정론적으로 도출.

슬라이스 1b (2026-06-14 대표님 "후보를 매매 논리로"). 후보는 이미 candidate_types(패턴)·
allowed_playbooks(전술)·engine_votes(신호)·key_levels(레벨)를 갖는다. 이 모듈은 그것들로부터
thesis_type(왜)·style(DAY/SWING)·expected_path(기대 시나리오)·invalidation(무효 조건)·
do_not_chase_above(추격 상한가)를 **결정론적으로** 채운다.

⚠️ 분류이지 점수가 아니다(원칙 G): 출력은 전부 trade-inert 라벨/계약 메타로, 랭킹·사이징에 영향이
없다(스캐너는 여전히 scout_score로만 랭크). 트레이더가 "어떤 규칙을 적용하고 언제 무효화하는지"를
아는 데 쓰인다. honest-None: 매핑이 불명확하면 None(강제 분류·날조 금지, 원칙 A).

초기 규칙이며 섀도우 매매 데이터로 정교화한다(대표님 build-first, 2026-06-14).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from common.contracts.candidate_schema import (
    EXPECTED_PATHS,
    INVALIDATION_CONDITIONS,
    THESIS_TYPES,
    KeyLevels,
)

# primary playbook → thesis_type (1:1 결정론 매핑). primary = allowed_playbooks[0](PLAYBOOK_ORDER 정렬).
_PLAYBOOK_THESIS: dict[str, str] = {
    "SWING_PULLBACK_BUY": "pullback_to_support_long",
    "INTRADAY_PULLBACK_RETEST": "pullback_to_support_long",
    "SWING_BREAKOUT": "breakout_momentum_long",
    "INTRADAY_ORB": "breakout_momentum_long",
    "INTRADAY_MOMENTUM_CHASE": "breakout_momentum_long",
    "INTRADAY_VWAP_RECLAIM": "oversold_reversion_long",
    "SWING_TREND_FOLLOW": "trend_follow_long",
    "EVENT_GAP_FILL": "gap_continuation_long",
    "EVENT_CONTINUATION": "event_catalyst_long",
}

# 더 구체적 신호가 있으면 primary playbook 도출을 override(우선순위 높은 것부터). votes는 실 태그
# 문자열(signal_enrichment/specialists, verbatim 확인). 빈 dominant 판정은 안 한다(태그 존재로만).
_OVERSOLD_VOTES = frozenset({
    "CONNORS_RSI_OVERSOLD", "CONNORS_RSI_STRONG_OVERSOLD",
    "OVERSOLD_REVERSAL_DETECTED", "TAIL_REVERSION_DETECTED",
})
_SUPPLY_VOTES = frozenset({
    "FOREIGN_BROKER_NET_BUY", "FOREIGN_MEMBER_ACCUMULATION",
    "SUPPLY_FOREIGN_INST_STREAK", "SUPPLY_ACCELERATING",
})

# thesis_type → 기대 시나리오(슬라이스 4 Zone Learning이 forward로 검증).
_THESIS_PATH: dict[str, str] = {
    "pullback_to_support_long": "pullback_to_support_rebound",
    "breakout_momentum_long": "breakout_extension",
    "oversold_reversion_long": "oversold_snapback",
    "sector_strength_long": "breakout_extension",
    "supply_accumulation_long": "breakout_extension",
    "gap_continuation_long": "gap_fill_continue",
    "trend_follow_long": "breakout_extension",
    "range_breakout_long": "range_break_expansion",
    "event_catalyst_long": "breakout_extension",
}

# thesis_type → 무효 조건(트레이더 평가기가 슬라이스 2에서 매 틱 평가). 트레이더에 종가가 없어
# *_intraday(장중 근사)를 정본으로 스탬프한다(S2-a, 대표님 결정 2026-06-15). regime_flip_bearish는
# 어휘 제외(소프트게이트 정책 보존, b1bbb73) → 매핑에서 제거(트레이더는 어차피 SKIP, 종목별 아닌
# 시장 신호라 종목 무효화에 부적합). sector_rs_break·rvol_collapse는 데이터/상태 조건이라 유지
# (트레이더가 sector_rs는 honest-skip·rvol은 라이브 평가).
_THESIS_INVALIDATION: dict[str, tuple[str, ...]] = {
    "pullback_to_support_long": ("support_break_intraday", "sector_rs_break"),
    "breakout_momentum_long": ("trigger_level_break_intraday", "rvol_collapse"),
    "oversold_reversion_long": ("support_break_intraday", "rvol_collapse"),
    "sector_strength_long": ("sector_rs_break", "support_break_intraday"),
    "supply_accumulation_long": ("support_break_intraday",),
    "gap_continuation_long": ("trigger_level_break_intraday", "vwap_loss_intraday"),
    "trend_follow_long": ("vwap_loss_intraday",),
    "range_breakout_long": ("trigger_level_break_intraday", "rvol_collapse"),
    "event_catalyst_long": ("trigger_level_break_intraday",),
}

# 상승 추격형(돌파/추세) vs 눌림형(되돌림 대기). do_not_chase 도출 시 기준 레벨과 버퍼가 다르다.
_CHASE_TYPES = frozenset({
    "breakout_momentum_long", "trend_follow_long", "gap_continuation_long",
    "range_breakout_long", "sector_strength_long", "supply_accumulation_long",
    "event_catalyst_long",
})
_PULLBACK_TYPES = frozenset({"pullback_to_support_long", "oversold_reversion_long"})
_CHASE_BUFFER_PCT = 3.0      # 돌파형: 돌파레벨 위 이 %까지만 추격 허용(그 위는 do_not_chase)
_PULLBACK_BUFFER_PCT = 2.0   # 눌림형: 지지 위 이 %까지만(이미 많이 오르면 추격 금지)


@dataclass(frozen=True)
class ThesisMeta:
    """후보의 매매 논리 메타(전부 trade-inert, 부재 시 None/())."""

    thesis_type: str | None
    style: str | None
    expected_path: str | None
    invalidation: tuple[str, ...]
    do_not_chase_above: float | None


def _derive_thesis_type(primary: str | None, votes: frozenset[str]) -> str | None:
    """primary playbook 1:1 매핑 + 구체 신호 override. 불명확하면 None(honest)."""
    base = _PLAYBOOK_THESIS.get(primary or "")
    # override: 과매도 반전 신호가 있으면(되돌림형이 더 정확한 의미) oversold로.
    if votes & _OVERSOLD_VOTES:
        return "oversold_reversion_long"
    # 수급 매집 신호가 있고 base가 돌파/추세가 아니면 supply로(매집 의미가 더 구체).
    if (votes & _SUPPLY_VOTES) and base in (None, "event_catalyst_long"):
        return "supply_accumulation_long"
    # 섹터 주도 + 눌림이면 섹터강세 동조로(대표님 'sector_pullback' 의도의 단일화).
    if "SECTOR_LEADING" in votes and base == "pullback_to_support_long":
        return "sector_strength_long"
    return base


def _derive_style(candidate_types: Sequence[str], primary: str | None) -> str | None:
    """SWING_* 패턴이 있으면 SWING, INTRADAY/EVENT/GAP 성향이면 DAY. 둘 다 없으면 None."""
    if any(t.startswith("SWING_") for t in candidate_types) or (primary or "").startswith("SWING_"):
        return "SWING"
    if (
        any(t.startswith(("INTRADAY_", "EVENT_", "GAP_")) for t in candidate_types)
        or (primary or "").startswith(("INTRADAY_", "EVENT_"))
    ):
        return "DAY"
    return None


def _first_finite(*vals: float | None) -> float | None:
    for v in vals:
        if v is not None and v == v and v not in (float("inf"), float("-inf")) and v > 0:
            return v
    return None


def _derive_do_not_chase(thesis_type: str | None, kl: KeyLevels) -> float | None:
    """추격 상한가 = 기준 레벨 x (1 + 버퍼). 레벨이 없으면 None(트레이더 watcher % 캡이 폴백)."""
    if thesis_type in _CHASE_TYPES:
        ref = _first_finite(kl.resistance_zone_hi, kl.resistance, kl.prior_high)
        if ref is not None:
            return round(ref * (1.0 + _CHASE_BUFFER_PCT / 100.0), 4)
    elif thesis_type in _PULLBACK_TYPES:
        ref = _first_finite(kl.support_zone_hi, kl.support, kl.prior_high)
        if ref is not None:
            return round(ref * (1.0 + _PULLBACK_BUFFER_PCT / 100.0), 4)
    return None


def classify_thesis(
    candidate_types: Sequence[str],
    allowed_playbooks: Sequence[str],
    engine_votes: Sequence[str],
    key_levels: KeyLevels,
) -> ThesisMeta:
    """후보 신호/레벨 → ThesisMeta(결정론·trade-inert·honest-None). 랭킹 무영향(원칙 G)."""
    primary = allowed_playbooks[0] if allowed_playbooks else None
    votes = frozenset(engine_votes)

    thesis_type = _derive_thesis_type(primary, votes)
    style = _derive_style(candidate_types, primary)
    expected_path = _THESIS_PATH.get(thesis_type or "")
    invalidation = _THESIS_INVALIDATION.get(thesis_type or "", ())
    do_not_chase_above = _derive_do_not_chase(thesis_type, key_levels)

    # SSOT 정합 가드(원칙 A): 매핑 테이블이 계약 화이트리스트를 벗어나면 fail-loud(드리프트 차단).
    if thesis_type is not None and thesis_type not in THESIS_TYPES:
        raise ValueError(f"thesis_type {thesis_type!r} not in candidate_schema.THESIS_TYPES")
    if expected_path is not None and expected_path not in EXPECTED_PATHS:
        raise ValueError(f"expected_path {expected_path!r} not in candidate_schema.EXPECTED_PATHS")
    for iv in invalidation:
        if iv not in INVALIDATION_CONDITIONS:
            raise ValueError(f"invalidation {iv!r} not in candidate_schema.INVALIDATION_CONDITIONS")

    return ThesisMeta(
        thesis_type=thesis_type,
        style=style,
        expected_path=expected_path,
        invalidation=invalidation,
        do_not_chase_above=do_not_chase_above,
    )
