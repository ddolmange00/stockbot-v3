"""차트패턴 엔진 어댑터(VCP·컵앤핸들·삼각형/플래그/쐐기/더블·트리플바텀·역H&S·라운딩·아일랜드 + bearish 컨텍스트).

adapters 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from stockbot.strategies.signals.specialists.adapters._helpers import (
    PATTERN_TARGET_KEY,
    _breakout_vote,
    _context_vote,
    _evaluated_false,
    _measured_move_target,
    _not_evaluated,
)
from stockbot.strategies.signals.specialists.ascending_triangle import detect_ascending_triangle
from stockbot.strategies.signals.specialists.bull_flag import detect_bull_flag
from stockbot.strategies.signals.specialists.bull_pennant import detect_bull_pennant
from stockbot.strategies.signals.specialists.cup_handle import detect_cup_handle
from stockbot.strategies.signals.specialists.descending_triangle import detect_descending_triangle
from stockbot.strategies.signals.specialists.double_bottom import detect_double_bottom
from stockbot.strategies.signals.specialists.double_top import detect_double_top
from stockbot.strategies.signals.specialists.falling_wedge import detect_falling_wedge
from stockbot.strategies.signals.specialists.head_shoulders_top import detect_head_shoulders_top
from stockbot.strategies.signals.specialists.inverse_head_shoulders import (
    detect_inverse_head_shoulders,
)
from stockbot.strategies.signals.specialists.island_bottom import detect_island_bottom
from stockbot.strategies.signals.specialists.price_channel import detect_price_channel
from stockbot.strategies.signals.specialists.rectangle_breakout import detect_rectangle_breakout
from stockbot.strategies.signals.specialists.rounding_bottom import detect_rounding_bottom
from stockbot.strategies.signals.specialists.symmetrical_triangle import detect_symmetrical_triangle
from stockbot.strategies.signals.specialists.triple_bottom import detect_triple_bottom
from stockbot.strategies.signals.specialists.vcp import detect_vcp


def vcp_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """VCP base detector → vote. resistance=pivot (breakout ref), support=base low."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("vcp_engine", "VCP", "NO_DAILY_HISTORY")
    result = detect_vcp(hist)
    if result is None:
        return _not_evaluated("vcp_engine", "VCP", "UNUSABLE_DAILY_HISTORY")
    if not result.is_vcp:
        return _evaluated_false("vcp_engine", "VCP")

    votes = ["VCP_DETECTED", f"VCP_STATE_{result.state.upper()}"]
    if result.near_pivot:
        votes.append("VCP_NEAR_PIVOT")
    key_levels: dict[str, float] = {}
    if result.pivot_price > 0:
        key_levels["resistance"] = result.pivot_price
    if result.base_low > 0:
        key_levels["support"] = result.base_low
    return SpecialistVote(
        engine_name="vcp_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: VCP_DETECTED 태그가 랭커 매트릭스 재구성으로 SWING_BREAKOUT 부여
    )


def cup_handle_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Cup-and-handle (O'Neil) base → vote. resistance=pivot(handle/right-rim high), support=handle low.

    돌파 setup(SWING_BREAKOUT)이므로 activation=level_respect+rvol_confirm(돌파 거래량 확인) —
    vcp/momentum_breakout 동형. family_scores 비움 = 측정후가중(원칙 G). 패턴 부재/이력 부족은 honest.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("cup_handle_engine", "CUP_HANDLE", "NO_DAILY_HISTORY")
    result = detect_cup_handle(hist)
    if result is None:
        return _not_evaluated("cup_handle_engine", "CUP_HANDLE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_cup_handle:
        return _evaluated_false("cup_handle_engine", "CUP_HANDLE")

    votes = ["CUP_HANDLE_DETECTED"]
    if result.near_pivot:
        votes.append("CUP_HANDLE_NEAR_PIVOT")
    key_levels: dict[str, float] = {}
    if result.pivot_price > 0:
        key_levels["resistance"] = result.pivot_price
    if result.handle_low > 0:
        key_levels["support"] = result.handle_low
    # measured-move(E2 §3-2 "돌파가 + 컵 깊이(컵 바닥→돌파선)"): 돌파선 = pivot_price(= max(right_rim,
    # handle highs), cup_handle.py:169) → 컵 깊이 = pivot_price - cup_low(base 혼합참조 금지·검수 MINOR-1).
    target = _measured_move_target(result.pivot_price, result.pivot_price - result.cup_low)
    if target is not None:
        key_levels[PATTERN_TARGET_KEY] = target
    return SpecialistVote(
        engine_name="cup_handle_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: CUP_HANDLE_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def rectangle_breakout_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """사각형/박스 돌파 → vote. resistance=box_top·support=box_bottom. SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("rectangle_breakout_engine", "RECTANGLE", "NO_DAILY_HISTORY")
    result = detect_rectangle_breakout(hist)
    if result is None:
        return _not_evaluated("rectangle_breakout_engine", "RECTANGLE", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2): 목표 = 돌파(box_top) + 박스 높이(box_top - box_bottom).
    target = _measured_move_target(result.box_top, result.box_top - result.box_bottom)
    return _breakout_vote(
        "rectangle_breakout_engine", "RECTANGLE",
        detected=result.is_rectangle_breakout, near=result.near_breakout,
        resistance=result.box_top, support=result.box_bottom, pattern_target=target,
    )


def ascending_triangle_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """상승삼각형(평평 저항+상승 저점) → vote. resistance=flat upper·support=rising trendline now."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("ascending_triangle_engine", "ASC_TRIANGLE", "NO_DAILY_HISTORY")
    result = detect_ascending_triangle(hist)
    if result is None:
        return _not_evaluated("ascending_triangle_engine", "ASC_TRIANGLE", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2 "삼각형 최대 높이(base) 투영"): 목표 = 돌파(flat 상단) + 삼각형 최대(base)
    # 높이. early_range_pct = (resistance - first_low)/resistance = base 폭 비율 → 높이 = 그 x resistance.
    target = _measured_move_target(result.resistance, result.early_range_pct * result.resistance)
    return _breakout_vote(
        "ascending_triangle_engine", "ASC_TRIANGLE",
        detected=result.is_ascending_triangle, near=result.near_resistance,
        resistance=result.resistance, support=result.support, pattern_target=target,
    )


def bull_flag_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """불 플래그(flagpole 후 좁은 평행 채널) → vote. resistance=flag_upper·support=flag_lower."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("bull_flag_engine", "BULL_FLAG", "NO_DAILY_HISTORY")
    result = detect_bull_flag(hist)
    if result is None:
        return _not_evaluated("bull_flag_engine", "BULL_FLAG", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2): 목표 = 돌파(flag_upper) + flagpole 수직 높이(pole_move=pole_high-pole_low).
    target = _measured_move_target(result.flag_upper, result.pole_move)
    return _breakout_vote(
        "bull_flag_engine", "BULL_FLAG",
        detected=result.is_bull_flag, near=result.near_breakout,
        resistance=result.flag_upper, support=result.flag_lower, pattern_target=target,
    )


def falling_wedge_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """하락쐐기(수렴 하락) 상단 돌파 → vote. resistance=upper_line_now·support=lower_line_now."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("falling_wedge_engine", "FALLING_WEDGE", "NO_DAILY_HISTORY")
    result = detect_falling_wedge(hist)
    if result is None:
        return _not_evaluated("falling_wedge_engine", "FALLING_WEDGE", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "falling_wedge_engine", "FALLING_WEDGE",
        detected=result.is_falling_wedge, near=(result.state == "near_breakout"),
        resistance=result.upper_line_now, support=result.lower_line_now,
    )


def double_bottom_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """더블바텀 W(두 저점+neckline) → vote. resistance=neckline·support=min(L1,L2). SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("double_bottom_engine", "DOUBLE_BOTTOM", "NO_DAILY_HISTORY")
    result = detect_double_bottom(hist)
    if result is None:
        return _not_evaluated("double_bottom_engine", "DOUBLE_BOTTOM", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2 "넥라인 + 패턴 높이"): 목표 = 넥라인 + (넥라인 - min(L1,L2)).
    target = _measured_move_target(
        result.neckline_price, result.neckline_price - result.support_price
    )
    return _breakout_vote(
        "double_bottom_engine", "DOUBLE_BOTTOM",
        detected=result.is_double_bottom, near=result.near_neckline,
        resistance=result.neckline_price, support=result.support_price, pattern_target=target,
    )


def bull_pennant_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """불 페넌트(flagpole 후 소형 수렴 삼각형) → vote. resistance=pennant_upper·support=pennant_lower."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("bull_pennant_engine", "BULL_PENNANT", "NO_DAILY_HISTORY")
    result = detect_bull_pennant(hist)
    if result is None:
        return _not_evaluated("bull_pennant_engine", "BULL_PENNANT", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2): 목표 = 돌파(pennant_upper) + flagpole 수직 높이(pole_move).
    target = _measured_move_target(result.pennant_upper, result.pole_move)
    return _breakout_vote(
        "bull_pennant_engine", "BULL_PENNANT",
        detected=result.is_bull_pennant, near=result.near_breakout,
        resistance=result.pennant_upper, support=result.pennant_lower, pattern_target=target,
    )


def inverse_head_shoulders_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """역헤드앤숄더(반전) neckline 돌파 → vote. resistance=neckline·support=우어깨 저점."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("inverse_head_shoulders_engine", "INVERSE_HS", "NO_DAILY_HISTORY")
    result = detect_inverse_head_shoulders(hist)
    if result is None:
        return _not_evaluated("inverse_head_shoulders_engine", "INVERSE_HS", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2 "넥라인 + 패턴 높이"): 목표 = 넥라인 + (넥라인 - HEAD 최저).
    target = _measured_move_target(result.neckline_price, result.neckline_price - result.head)
    return _breakout_vote(
        "inverse_head_shoulders_engine", "INVERSE_HS",
        detected=result.is_inverse_hs, near=result.near_neckline,
        resistance=result.neckline_price, support=result.support_price, pattern_target=target,
    )


def triple_bottom_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """트리플바텀(세 유사 저점+neckline) 돌파 → vote. resistance=neckline·support=저점 cluster."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("triple_bottom_engine", "TRIPLE_BOTTOM", "NO_DAILY_HISTORY")
    result = detect_triple_bottom(hist)
    if result is None:
        return _not_evaluated("triple_bottom_engine", "TRIPLE_BOTTOM", "UNUSABLE_DAILY_HISTORY")
    # measured-move(E2 §3-2 "넥라인 + 패턴 높이"): 목표 = 넥라인 + (넥라인 - min(L1,L2,L3)).
    target = _measured_move_target(
        result.neckline_price, result.neckline_price - result.support_price
    )
    return _breakout_vote(
        "triple_bottom_engine", "TRIPLE_BOTTOM",
        detected=result.is_triple_bottom, near=result.near_neckline,
        resistance=result.neckline_price, support=result.support_price, pattern_target=target,
    )


def rounding_bottom_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """라운딩바텀/소서(완만 U자) → vote. resistance=left rim·support=saucer low. SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("rounding_bottom_engine", "ROUNDING_BOTTOM", "NO_DAILY_HISTORY")
    result = detect_rounding_bottom(hist)
    if result is None:
        return _not_evaluated("rounding_bottom_engine", "ROUNDING_BOTTOM", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "rounding_bottom_engine", "ROUNDING_BOTTOM",
        detected=result.is_rounding_bottom, near=result.near_rim,
        resistance=result.left_rim, support=result.saucer_low,
    )


def symmetrical_triangle_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """대칭삼각형(coil, neutral) → vote. 상방 돌파만 진입 setup(SWING_BREAKOUT), 하방/forming은 측정 태그.

    resistance=upper_line_now·support=lower_line_now. 방향 중립이라 breakout_direction이 'up'일 때만
    SYM_TRIANGLE_BREAKOUT_UP 태그(랭커 매트릭스 재구성이 SWING_BREAKOUT 부여) + activation 을 단다(돌파 방향
    예단 금지·DETECTED 단독은 하방/중립 포함이라 미부여). SL1b: 어댑터 stamp 폐기. family_scores 비움."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("symmetrical_triangle_engine", "SYM_TRIANGLE", "NO_DAILY_HISTORY")
    result = detect_symmetrical_triangle(hist)
    if result is None:
        return _not_evaluated("symmetrical_triangle_engine", "SYM_TRIANGLE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_symmetrical_triangle:
        return _evaluated_false("symmetrical_triangle_engine", "SYM_TRIANGLE")
    votes = ["SYM_TRIANGLE_DETECTED"]
    is_up = result.breakout_direction == "up"
    if is_up:
        votes.append("SYM_TRIANGLE_BREAKOUT_UP")
    elif result.breakout_direction == "down":
        votes.append("SYM_TRIANGLE_BREAKOUT_DOWN")
    key_levels: dict[str, float] = {}
    if result.upper_line_now > 0:
        key_levels["resistance"] = result.upper_line_now
    if result.lower_line_now > 0:
        key_levels["support"] = result.lower_line_now
    # measured-move(E2 §3-2 "돌파레벨 + 삼각형 최대 높이(base)"): 방향 중립 코일이라 **상방 돌파 확정
    # (is_up)일 때만** 목표(돌파 방향 예단 금지·playbook/activation 조건과 정합). base 높이 = start_width
    # (삼각형 시작=가장 넓은 지점 세로폭).
    if is_up:
        target = _measured_move_target(result.upper_line_now, result.start_width)
        if target is not None:
            key_levels[PATTERN_TARGET_KEY] = target
    return SpecialistVote(
        engine_name="symmetrical_triangle_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"] if is_up else [],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: SYM_TRIANGLE_BREAKOUT_UP 태그(is_up)가 랭커 매트릭스 재구성으로 부여
    )


def island_bottom_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """아일랜드 바텀(bullish 반전) → vote. resistance=갭업봉 저가·support=island low. SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("island_bottom_engine", "ISLAND_BOTTOM", "NO_DAILY_HISTORY")
    result = detect_island_bottom(hist)
    if result is None:
        return _not_evaluated("island_bottom_engine", "ISLAND_BOTTOM", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "island_bottom_engine", "ISLAND_BOTTOM",
        detected=result.is_island_bottom, near=result.near_resistance,
        resistance=result.gap_up_low, support=result.support_price,
    )


def descending_triangle_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """하락삼각형(bearish risk, 롱 회피/측정) → vote-only. support=flat lower·resistance=하락 상단선."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("descending_triangle_engine", "DESC_TRIANGLE", "NO_DAILY_HISTORY")
    result = detect_descending_triangle(hist)
    if result is None:
        return _not_evaluated("descending_triangle_engine", "DESC_TRIANGLE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_descending_triangle:
        return _evaluated_false("descending_triangle_engine", "DESC_TRIANGLE")
    votes = ["DESC_TRIANGLE_DETECTED"]
    if result.breakdown:
        votes.append("DESC_TRIANGLE_BREAKDOWN")
    elif result.near_support:
        votes.append("DESC_TRIANGLE_NEAR_SUPPORT")
    return _context_vote("descending_triangle_engine", votes,
                         resistance=result.resistance, support=result.support)


def double_top_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """더블탑 M(bearish risk, 롱 회피/측정) → vote-only. support=neckline·resistance=double-top cap."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("double_top_engine", "DOUBLE_TOP", "NO_DAILY_HISTORY")
    result = detect_double_top(hist)
    if result is None:
        return _not_evaluated("double_top_engine", "DOUBLE_TOP", "UNUSABLE_DAILY_HISTORY")
    if not result.is_double_top:
        return _evaluated_false("double_top_engine", "DOUBLE_TOP")
    votes = ["DOUBLE_TOP_DETECTED"]
    if result.near_neckline:
        votes.append("DOUBLE_TOP_NEAR_NECKLINE")
    return _context_vote("double_top_engine", votes,
                         resistance=result.resistance_price, support=result.neckline_price)


def head_shoulders_top_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """헤드앤숄더 탑(bearish risk, 롱 회피/측정) → vote-only. support=neckline·resistance=head."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("head_shoulders_top_engine", "HS_TOP", "NO_DAILY_HISTORY")
    result = detect_head_shoulders_top(hist)
    if result is None:
        return _not_evaluated("head_shoulders_top_engine", "HS_TOP", "UNUSABLE_DAILY_HISTORY")
    if not result.is_hs_top:
        return _evaluated_false("head_shoulders_top_engine", "HS_TOP")
    votes = ["HS_TOP_DETECTED"]
    if result.near_neckline:
        votes.append("HS_TOP_NEAR_NECKLINE")
    return _context_vote("head_shoulders_top_engine", votes,
                         resistance=result.resistance_price, support=result.neckline_price)


def price_channel_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """가격 채널(context, 진입 단독 아님) → vote-only. resistance=upper line·support=lower line."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("price_channel_engine", "PRICE_CHANNEL", "NO_DAILY_HISTORY")
    result = detect_price_channel(hist)
    if result is None:
        return _not_evaluated("price_channel_engine", "PRICE_CHANNEL", "UNUSABLE_DAILY_HISTORY")
    if not result.is_price_channel:
        return _evaluated_false("price_channel_engine", "PRICE_CHANNEL")
    votes = [f"PRICE_CHANNEL_{str(result.channel_type).upper()}"]
    return _context_vote("price_channel_engine", votes,
                         resistance=result.upper_line_now, support=result.lower_line_now)
