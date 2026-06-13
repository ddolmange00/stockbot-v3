"""Adapters: daily-bar archetype detectors → ``SpecialistVote``.

These wire the pure daily-structure detectors (VCP / oversold-reversal / gapdown-reclaim)
into the scanner funnel as registered specialist engines. They read
``classified.completed_daily_history`` and map a detector result onto a ``SpecialistVote``.

Three honest states are kept DISTINCT (a high-recall funnel must never let missing data
masquerade as "no pattern", which would poison forward-verdict calibration):

* NOT EVALUATED — no history attached, or detector returned ``None`` (too short /
  invalid bars). Emits ``<PREFIX>_NOT_EVALUATED:<reason>`` and nothing else.
* EVALUATED FALSE — history sufficient, but the structure is absent. Emits
  ``<PREFIX>_EVALUATED_FALSE`` only (provenance: "we checked, it isn't one").
* DETECTED — the structure is present. Emits the detect vote, the measured key levels,
  the matching allowed playbook, and the activation conditions a watcher should require.

Per V3 §6.7, these engines leave ``family_scores`` EMPTY (zero ranking influence) until a
forward-verdict sample justifies measured weights — identical to ``signal_enrichment``'s
treatment of supply/short signals. They only TAG (engine_votes) and supply levels /
playbooks / activation conditions, all drawn from the candidate-schema whitelists.
"""
from __future__ import annotations

from v3_discord.scanner.anchored_vwap import compute_anchored_vwap
from v3_discord.scanner.connors_rsi import compute_connors_rsi
from v3_discord.scanner.models import ClassifiedCandidate, SpecialistVote
from v3_discord.scanner.specialists.ascending_triangle import detect_ascending_triangle
from v3_discord.scanner.specialists.bull_flag import detect_bull_flag
from v3_discord.scanner.specialists.bull_pennant import detect_bull_pennant
from v3_discord.scanner.specialists.cup_handle import detect_cup_handle
from v3_discord.scanner.specialists.descending_triangle import detect_descending_triangle
from v3_discord.scanner.specialists.double_bottom import detect_double_bottom
from v3_discord.scanner.specialists.double_top import detect_double_top
from v3_discord.scanner.specialists.falling_wedge import detect_falling_wedge
from v3_discord.scanner.specialists.gapdown import detect_gapdown_reclaim
from v3_discord.scanner.specialists.gapup_continuation import detect_gap_up_continuation
from v3_discord.scanner.specialists.head_shoulders_top import detect_head_shoulders_top
from v3_discord.scanner.specialists.inverse_head_shoulders import detect_inverse_head_shoulders
from v3_discord.scanner.specialists.island_bottom import detect_island_bottom
from v3_discord.scanner.specialists.momentum import (
    detect_52w_breakout,
    detect_pocket_pivot,
)
from v3_discord.scanner.specialists.oversold import detect_oversold_reversal
from v3_discord.scanner.specialists.price_channel import detect_price_channel
from v3_discord.scanner.specialists.pullback import detect_52w_high_pullback
from v3_discord.scanner.specialists.rectangle_breakout import detect_rectangle_breakout
from v3_discord.scanner.specialists.reversal_confirmation import (
    TAG_CAPITULATION_VOLUME,
    TAG_NO_REVERSAL,
    TAG_REVERSAL_CONFIRMED,
    compute_reversal_signal,
)
from v3_discord.scanner.specialists.rounding_bottom import detect_rounding_bottom
from v3_discord.scanner.specialists.squeeze import (
    detect_bb_squeeze,
    detect_ttm_squeeze,
)
from v3_discord.scanner.specialists.symmetrical_triangle import detect_symmetrical_triangle
from v3_discord.scanner.specialists.tail_reversion import detect_tail_risk_reversion
from v3_discord.scanner.specialists.trend_state import compute_trend_state
from v3_discord.scanner.specialists.triple_bottom import detect_triple_bottom
from v3_discord.scanner.specialists.vcp import detect_vcp
from v3_discord.scanner.specialists.volume_dryup import detect_volume_dryup
from v3_discord.scanner.specialists.volume_surge import detect_volume_money_surge
from v3_discord.scanner.weekly_bars import compute_mtf_confluence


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


def trend_state_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """종목 자체 추세 상태(3-state) 태그 — S1 cohort 분류축(measure-first, family 무접촉).

    daily-structure 엔진처럼 history 있으면 항상 실행되되, 발화/미발화가 아니라 **항상 상태 태그**를
    emit한다(close_strength 동형 always-tag): STOCK_TREND_UPTREND/DOWNTREND/SIDEWAYS. 이 태그는
    랭킹·activation·진입 무영향(family={}·key_levels={}·playbook 없음) — 측정 cohort 그룹핑용 뿐.
    history 부재/불충분 → NOT_EVALUATED(honest, "추세 없음" 날조 아님).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("trend_state_engine", "STOCK_TREND", "NO_DAILY_HISTORY")
    result = compute_trend_state(hist)
    if result is None:
        return _not_evaluated("trend_state_engine", "STOCK_TREND", "UNUSABLE_DAILY_HISTORY")
    return SpecialistVote(
        engine_name="trend_state_engine",
        family_scores={},
        votes=[f"STOCK_TREND_{result.state.value.upper()}"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def reversal_confirmation_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """falling-knife / 반전 확정 신호 태그 — S4 cohort 분류축(measure-first, family 무접촉).

    trend_state와 동형 always-tag: history 있으면 REVERSAL_CANDLE_CONFIRMED(반등봉 확정) 또는
    NO_REVERSAL_CANDLE(아직 미확정=떨어지는 칼 가능)를 항상 emit + 항복거래량이면 CAPITULATION_VOLUME
    추가. 랭킹/진입/activation 무영향(family={}·playbook 없음) — "지지선이 뚫리는지 vs 지지하는지"를
    S1(추세)·S3(confluence)와 교차 측정하는 cohort 그룹핑용. history 부재/불충분 → NOT_EVALUATED.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("reversal_confirmation_engine", "REVERSAL", "NO_DAILY_HISTORY")
    result = compute_reversal_signal(hist)
    if result is None:
        return _not_evaluated("reversal_confirmation_engine", "REVERSAL", "UNUSABLE_DAILY_HISTORY")
    votes = [TAG_REVERSAL_CONFIRMED if result.is_reversal_candle else TAG_NO_REVERSAL]
    if result.has_capitulation:
        votes.append(TAG_CAPITULATION_VOLUME)
    return SpecialistVote(
        engine_name="reversal_confirmation_engine",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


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
        allowed_playbooks=["SWING_BREAKOUT"],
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
    return SpecialistVote(
        engine_name="cup_handle_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["SWING_BREAKOUT"],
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


def rectangle_breakout_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """사각형/박스 돌파 → vote. resistance=box_top·support=box_bottom. SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("rectangle_breakout_engine", "RECTANGLE", "NO_DAILY_HISTORY")
    result = detect_rectangle_breakout(hist)
    if result is None:
        return _not_evaluated("rectangle_breakout_engine", "RECTANGLE", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "rectangle_breakout_engine", "RECTANGLE",
        detected=result.is_rectangle_breakout, near=result.near_breakout,
        resistance=result.box_top, support=result.box_bottom,
    )


def ascending_triangle_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """상승삼각형(평평 저항+상승 저점) → vote. resistance=flat upper·support=rising trendline now."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("ascending_triangle_engine", "ASC_TRIANGLE", "NO_DAILY_HISTORY")
    result = detect_ascending_triangle(hist)
    if result is None:
        return _not_evaluated("ascending_triangle_engine", "ASC_TRIANGLE", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "ascending_triangle_engine", "ASC_TRIANGLE",
        detected=result.is_ascending_triangle, near=result.near_resistance,
        resistance=result.resistance, support=result.support,
    )


def bull_flag_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """불 플래그(flagpole 후 좁은 평행 채널) → vote. resistance=flag_upper·support=flag_lower."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("bull_flag_engine", "BULL_FLAG", "NO_DAILY_HISTORY")
    result = detect_bull_flag(hist)
    if result is None:
        return _not_evaluated("bull_flag_engine", "BULL_FLAG", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "bull_flag_engine", "BULL_FLAG",
        detected=result.is_bull_flag, near=result.near_breakout,
        resistance=result.flag_upper, support=result.flag_lower,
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
    return _breakout_vote(
        "double_bottom_engine", "DOUBLE_BOTTOM",
        detected=result.is_double_bottom, near=result.near_neckline,
        resistance=result.neckline_price, support=result.support_price,
    )


def bull_pennant_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """불 페넌트(flagpole 후 소형 수렴 삼각형) → vote. resistance=pennant_upper·support=pennant_lower."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("bull_pennant_engine", "BULL_PENNANT", "NO_DAILY_HISTORY")
    result = detect_bull_pennant(hist)
    if result is None:
        return _not_evaluated("bull_pennant_engine", "BULL_PENNANT", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "bull_pennant_engine", "BULL_PENNANT",
        detected=result.is_bull_pennant, near=result.near_breakout,
        resistance=result.pennant_upper, support=result.pennant_lower,
    )


def inverse_head_shoulders_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """역헤드앤숄더(반전) neckline 돌파 → vote. resistance=neckline·support=우어깨 저점."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("inverse_head_shoulders_engine", "INVERSE_HS", "NO_DAILY_HISTORY")
    result = detect_inverse_head_shoulders(hist)
    if result is None:
        return _not_evaluated("inverse_head_shoulders_engine", "INVERSE_HS", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "inverse_head_shoulders_engine", "INVERSE_HS",
        detected=result.is_inverse_hs, near=result.near_neckline,
        resistance=result.neckline_price, support=result.support_price,
    )


def triple_bottom_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """트리플바텀(세 유사 저점+neckline) 돌파 → vote. resistance=neckline·support=저점 cluster."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("triple_bottom_engine", "TRIPLE_BOTTOM", "NO_DAILY_HISTORY")
    result = detect_triple_bottom(hist)
    if result is None:
        return _not_evaluated("triple_bottom_engine", "TRIPLE_BOTTOM", "UNUSABLE_DAILY_HISTORY")
    return _breakout_vote(
        "triple_bottom_engine", "TRIPLE_BOTTOM",
        detected=result.is_triple_bottom, near=result.near_neckline,
        resistance=result.neckline_price, support=result.support_price,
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
    playbook/activation을 단다(돌파 방향 예단 금지·measure-first). family_scores 비움(원칙 G)."""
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
    return SpecialistVote(
        engine_name="symmetrical_triangle_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"] if is_up else [],
        risk_flags=[],
        allowed_playbooks=["SWING_BREAKOUT"] if is_up else [],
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


def oversold_reversal_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Oversold-reversal (mean reversion in a secular uptrend) → vote. support=recent low."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("oversold_reversal_engine", "OVERSOLD_REVERSAL", "NO_DAILY_HISTORY")
    result = detect_oversold_reversal(hist)
    if result is None:
        return _not_evaluated(
            "oversold_reversal_engine", "OVERSOLD_REVERSAL", "UNUSABLE_DAILY_HISTORY"
        )
    if not result.is_oversold_reversal:
        return _evaluated_false("oversold_reversal_engine", "OVERSOLD_REVERSAL")

    key_levels: dict[str, float] = {}
    if result.recent_low > 0:
        key_levels["support"] = result.recent_low
    return SpecialistVote(
        engine_name="oversold_reversal_engine",
        family_scores={},
        votes=["OVERSOLD_REVERSAL_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect"],
        risk_flags=[],
        allowed_playbooks=["SWING_PULLBACK_BUY"],
    )


def gapdown_reclaim_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Gap-down-reclaim (gapped down, recovered intraday) → vote.

    The detector exposes no clean support/resistance level (only gap/recovery facts),
    so key_levels is left empty rather than fabricating one.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("gapdown_reclaim_engine", "GAPDOWN_RECLAIM", "NO_DAILY_HISTORY")
    result = detect_gapdown_reclaim(hist)
    if result is None:
        return _not_evaluated(
            "gapdown_reclaim_engine", "GAPDOWN_RECLAIM", "UNUSABLE_DAILY_HISTORY"
        )
    if not result.is_gapdown_reclaim:
        return _evaluated_false("gapdown_reclaim_engine", "GAPDOWN_RECLAIM")

    return SpecialistVote(
        engine_name="gapdown_reclaim_engine",
        family_scores={},
        votes=["GAPDOWN_RECLAIM_DETECTED"],
        key_levels={},
        activation_conditions=["rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["EVENT_GAP_FILL"],
    )


def gap_up_continuation_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """갭업 후 고가 유지(continuation) 디텍터 → **vote-only 태그**(playbook/activation/key_levels 없음).

    Codex MAJOR: SWING_BREAKOUT playbook은 다운스트림에서 trade thesis를 변질시킨다 — activation_policy가
    level_respect를 자동추가하고 watcher가 resistance/prior_high를 돌파기준으로, writer가 prior_high를
    fallback key level로 박아, 결국 "전고점 돌파 매수"로 해석된다. 그러나 V2 원본은 갭봉 **종가 진입**
    continuation(돌파 아님)이다. 따라서 진입 주장(playbook/activation) 없이 측정 태그만 emit — 실제 진입은
    gap-up continuation 전용 activation/watch 계약을 정의한 뒤(measure-then-weight, tail_reversion과 동형).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("gap_up_continuation_engine", "GAP_UP_CONT", "NO_DAILY_HISTORY")
    result = detect_gap_up_continuation(hist)
    if result is None:
        return _not_evaluated("gap_up_continuation_engine", "GAP_UP_CONT", "UNUSABLE_DAILY_HISTORY")
    if not result.is_gap_up_continuation:
        return _evaluated_false("gap_up_continuation_engine", "GAP_UP_CONT")

    return SpecialistVote(
        engine_name="gap_up_continuation_engine",
        family_scores={},
        votes=["GAP_UP_CONTINUATION_DETECTED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def momentum_breakout_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """52주 신고가 돌파 디텍터 → vote. resistance=52주 고가(돌파 ref). SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("momentum_breakout_engine", "MOMENTUM_52W", "NO_DAILY_HISTORY")
    result = detect_52w_breakout(hist)
    if result is None:
        return _not_evaluated("momentum_breakout_engine", "MOMENTUM_52W", "UNUSABLE_DAILY_HISTORY")
    if not result.is_breakout:
        return _evaluated_false("momentum_breakout_engine", "MOMENTUM_52W")

    key_levels: dict[str, float] = {}
    if result.high_52w > 0:
        key_levels["resistance"] = result.high_52w
    return SpecialistVote(
        engine_name="momentum_breakout_engine",
        family_scores={},
        votes=["MOMENTUM_52W_BREAKOUT_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["SWING_BREAKOUT"],
    )


def pocket_pivot_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """포켓 피벗 디텍터 → **vote-only 태그**(playbook/activation/key_levels 없음).

    상승추세 내 매집 재개(O'Neil) 신호이나 clean한 진입 레벨이 없다(레벨 날조 금지). watcher는
    SWING_TREND_FOLLOW를 support 기반 PULLBACK으로만 해석하므로(watcher.py _PLAYBOOK_SPEC),
    support 없이 이 playbook을 달면 트레이더에서 trigger=None → 영구 WATCH가 되는 dangling 진입
    계약이 된다(2026-06-11 라이브 음성경로 검증서 적발, Codex 교차확인). gap_up_continuation 선례와
    동형 — 진입 주장(playbook/activation) 없이 측정 태그만 emit하고, 실제 진입은 pocket pivot 전용
    진입 계약(검증된 invalidation level + watcher/sizer 배선)을 measure-then-weight 통과 후 정의한다.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("pocket_pivot_engine", "POCKET_PIVOT", "NO_DAILY_HISTORY")
    result = detect_pocket_pivot(hist)
    if result is None:
        return _not_evaluated("pocket_pivot_engine", "POCKET_PIVOT", "UNUSABLE_DAILY_HISTORY")
    if not result.is_pocket_pivot:
        return _evaluated_false("pocket_pivot_engine", "POCKET_PIVOT")

    return SpecialistVote(
        engine_name="pocket_pivot_engine",
        family_scores={},
        votes=["POCKET_PIVOT_DETECTED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def bb_squeeze_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Bollinger 스퀴즈 돌파 디텍터 → vote. resistance=어제 상단밴드(돌파 ref). SWING_BREAKOUT.

    돌파 레벨이 명확(어제 BB 상단)하므로 activation은 level_respect+rvol_confirm(거래량 확인).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("bb_squeeze_engine", "BB_SQUEEZE", "NO_DAILY_HISTORY")
    result = detect_bb_squeeze(hist)
    if result is None:
        return _not_evaluated("bb_squeeze_engine", "BB_SQUEEZE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_bb_squeeze_breakout:
        return _evaluated_false("bb_squeeze_engine", "BB_SQUEEZE")

    key_levels: dict[str, float] = {}
    if result.bb_upper_yest > 0:
        key_levels["resistance"] = result.bb_upper_yest
    return SpecialistVote(
        engine_name="bb_squeeze_engine",
        family_scores={},
        votes=["BB_SQUEEZE_BREAKOUT_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["SWING_BREAKOUT"],
    )


def ttm_squeeze_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """TTM 스퀴즈 발화(상방) 디텍터 → vote. support=BB 미드라인(가격이 위에 있는 기준). SWING_BREAKOUT.

    레벨 돌파가 아니라 변동성 확장+모멘텀 발화라, 돌파 레벨은 날조하지 않고 BB 미드만 support로
    제공(가격이 그 위에 있는 실측 레벨). 거래량이 신호 핵심 → rvol_confirm.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("ttm_squeeze_engine", "TTM_SQUEEZE", "NO_DAILY_HISTORY")
    result = detect_ttm_squeeze(hist)
    if result is None:
        return _not_evaluated("ttm_squeeze_engine", "TTM_SQUEEZE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_ttm_fire:
        return _evaluated_false("ttm_squeeze_engine", "TTM_SQUEEZE")

    key_levels: dict[str, float] = {}
    if result.bb_mid > 0:
        key_levels["support"] = result.bb_mid
    return SpecialistVote(
        engine_name="ttm_squeeze_engine",
        family_scores={},
        votes=["TTM_SQUEEZE_FIRE_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["SWING_BREAKOUT"],
    )


def volume_money_surge_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """거래대금 폭증+양봉 디텍터 → vote. 거래량이 신호 핵심(Llorente) → SWING_TREND_FOLLOW.

    support=폭증봉 저가(연속성이 지켜야 할 바닥) — watcher가 SWING_TREND_FOLLOW를 이 support로
    트리거할 수 있게 실측 레벨을 제공(Codex MAJOR: level 없으면 WATCH 고착). 날조 아님(실 저가).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("volume_money_surge_engine", "VOLUME_SURGE", "NO_DAILY_HISTORY")
    result = detect_volume_money_surge(hist)
    if result is None:
        return _not_evaluated(
            "volume_money_surge_engine", "VOLUME_SURGE", "UNUSABLE_DAILY_HISTORY"
        )
    if not result.is_money_surge:
        return _evaluated_false("volume_money_surge_engine", "VOLUME_SURGE")

    key_levels: dict[str, float] = {}
    if result.surge_low > 0:
        key_levels["support"] = result.surge_low
    return SpecialistVote(
        engine_name="volume_money_surge_engine",
        family_scores={},
        votes=["VOLUME_MONEY_SURGE_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=["SWING_TREND_FOLLOW"],
    )


def volume_dryup_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """거래량 고갈 풀백 재진입 디텍터 → vote. support=MA20(추세지지, 가격이 위에 있는 실측 레벨).

    상승 진행 중 얕은 조정 + 거래량 dry-up(매도 고갈) + MA20 위 = VCP 마지막 수축/Stage-2 재진입
    (Minervini/Weinstein). pullback hold 재진입(SWING_PULLBACK_BUY)이므로 activation=level_respect
    (MA20 지지 확인). 거래량 dry-up 자체가 이미 신호의 일부라 미래 rvol_confirm을 요구하지 않는다
    (oversold/pullback_52w 선례 — 거래량 thesis가 진입조건이 아닌 풀백류는 level_respect만).
    레벨은 실측 MA20(날조 아님). family_scores 비움 = 랭킹 무영향(측정 후 가중, V3 ⑤).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("volume_dryup_engine", "VOLUME_DRYUP", "NO_DAILY_HISTORY")
    result = detect_volume_dryup(hist)
    if result is None:
        return _not_evaluated("volume_dryup_engine", "VOLUME_DRYUP", "UNUSABLE_DAILY_HISTORY")
    if not result.is_dryup_pullback:
        return _evaluated_false("volume_dryup_engine", "VOLUME_DRYUP")

    key_levels: dict[str, float] = {}
    if result.ma20 > 0:
        key_levels["support"] = result.ma20
    return SpecialistVote(
        engine_name="volume_dryup_engine",
        family_scores={},
        votes=["VOLUME_DRYUP_PULLBACK_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect"],
        risk_flags=[],
        allowed_playbooks=["SWING_PULLBACK_BUY"],
    )


def pullback_52w_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """52주高 풀백 진입 디텍터 → vote. resistance=52주高(목표/되돌림 기준)·support=MA50(추세지지).

    mean-reversion 풀백(SWING_PULLBACK_BUY)이라 거래량 thesis 아님 → activation=level_respect만.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("pullback_52w_engine", "PULLBACK_52W", "NO_DAILY_HISTORY")
    result = detect_52w_high_pullback(hist)
    if result is None:
        return _not_evaluated("pullback_52w_engine", "PULLBACK_52W", "UNUSABLE_DAILY_HISTORY")
    if not result.is_pullback_buy:
        return _evaluated_false("pullback_52w_engine", "PULLBACK_52W")

    key_levels: dict[str, float] = {}
    if result.high_52w > 0:
        key_levels["resistance"] = result.high_52w
    if result.ma_fast_value > 0:
        key_levels["support"] = result.ma_fast_value
    return SpecialistVote(
        engine_name="pullback_52w_engine",
        family_scores={},
        votes=["PULLBACK_52W_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect"],
        risk_flags=[],
        allowed_playbooks=["SWING_PULLBACK_BUY"],
    )


def tail_reversion_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """패닉 급락 반전 디텍터 → **vote-only 태그**(playbook/key_levels 없음).

    Codex MAJOR: 발화봉은 아직 떨어지는 red 패닉일(바운스 미확정)이고, 52주低는 진입레벨이 아니라
    리스크 바닥이다. support=52주低 + SWING_PULLBACK_BUY로 매핑하면 watcher가 "52주低 재접근 매수"
    로 해석해 **thesis가 역전**(반전이 아니라 더 깊은 knife 매수)된다. 따라서 진입 주장(playbook)을
    내지 않고 측정 태그만 emit — 실제 진입은 바운스 확정 기준을 정의한 뒤(measure-then-weight).
    falling-knife 리스크는 vote 이름·tag-only 자체로 표면화(RISK_FLAGS 화이트리스트엔 해당 플래그 없음).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("tail_reversion_engine", "TAIL_REVERSION", "NO_DAILY_HISTORY")
    result = detect_tail_risk_reversion(hist)
    if result is None:
        return _not_evaluated("tail_reversion_engine", "TAIL_REVERSION", "UNUSABLE_DAILY_HISTORY")
    if not result.is_tail_reversion:
        return _evaluated_false("tail_reversion_engine", "TAIL_REVERSION")

    return SpecialistVote(
        engine_name="tail_reversion_engine",
        family_scores={},
        votes=["TAIL_REVERSION_DETECTED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def connors_rsi_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Connors RSI(2) 합성 디텍터 → **vote-only soft 태그**(playbook/key_levels/activation 없음).

    Connors RSI는 단기 mean-reversion CONTEXT(과매도/과매수 정도)일 뿐 진입 thesis가 아니다 —
    close_strength와 동형으로 측정 태그만 emit한다(measure-then-weight, V3 ⑤). STRONG_OVERSOLD/
    OVERSOLD는 매수 setup 후보, STRONG_OVERBOUGHT/OVERBOUGHT는 과열(추격 회피) 신호.
    중립(neutral band)은 vote 없이 EVALUATED_FALSE(검사했으나 신호 없음).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("connors_rsi_engine", "CONNORS_RSI", "NO_DAILY_HISTORY")
    result = compute_connors_rsi(hist)
    if result is None:
        return _not_evaluated("connors_rsi_engine", "CONNORS_RSI", "UNUSABLE_DAILY_HISTORY")

    votes: list[str] = []
    if result.is_strong_oversold:
        votes.append("CONNORS_RSI_STRONG_OVERSOLD")
    elif result.is_oversold:
        votes.append("CONNORS_RSI_OVERSOLD")
    elif result.is_strong_overbought:
        votes.append("CONNORS_RSI_STRONG_OVERBOUGHT")
    elif result.is_overbought:
        votes.append("CONNORS_RSI_OVERBOUGHT")
    if not votes:
        return _evaluated_false("connors_rsi_engine", "CONNORS_RSI")
    return SpecialistVote(
        engine_name="connors_rsi_engine",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def anchored_vwap_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Event-anchored VWAP 디텍터 → vote + key_levels(near anchor일 때만).

    near_high_anchor_support → 신고가 후 누적 VWAP이 동적 SUPPORT(가격이 근접/위) → support 레벨 제공.
    near_low_anchor_reversal → 단기 저점 후 누적 VWAP 근접(반등 후보) → support 레벨 제공.
    reclaim(약세→VWAP 회복)은 별도 태그로 표면화. 진입 playbook/activation은 emit하지 않는다 —
    anchored VWAP은 동적 지지/저항 CONTEXT이지 그 자체로 진입 트리거가 아니다(measure-then-weight,
    V3 ⑤; intraday_vote·tail_reversion과 동형으로 playbook 변질 회피). 레벨은 실측 VWAP(날조 아님).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("anchored_vwap_engine", "ANCHORED_VWAP", "NO_DAILY_HISTORY")
    result = compute_anchored_vwap(hist)
    if result is None:
        return _not_evaluated("anchored_vwap_engine", "ANCHORED_VWAP", "UNUSABLE_DAILY_HISTORY")
    if result.primary_signal == "neutral":
        return _evaluated_false("anchored_vwap_engine", "ANCHORED_VWAP")

    votes: list[str] = []
    key_levels: dict[str, float] = {}
    if result.primary_signal == "near_high_anchor_support":
        votes.append("ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT")
        if result.high_anchor is not None and result.high_anchor.vwap_now > 0:
            key_levels["support"] = result.high_anchor.vwap_now
    elif result.primary_signal == "near_low_anchor_reversal":
        votes.append("ANCHORED_VWAP_LOW_ANCHOR_REVERSAL")
        if result.low_anchor is not None and result.low_anchor.vwap_now > 0:
            key_levels["support"] = result.low_anchor.vwap_now
    elif result.primary_signal == "above_both":
        votes.append("ANCHORED_VWAP_ABOVE_BOTH")
    elif result.primary_signal == "below_both":
        votes.append("ANCHORED_VWAP_BELOW_BOTH")
    if result.reclaimed_high_anchor or result.reclaimed_low_anchor:
        votes.append("ANCHORED_VWAP_RECLAIM")
    if not votes:
        return _evaluated_false("anchored_vwap_engine", "ANCHORED_VWAP")
    return SpecialistVote(
        engine_name="anchored_vwap_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def mtf_confluence_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """다중 시간프레임(일봉 ∧ 주봉) 추세 합치 디텍터 → **vote-only soft 태그**.

    MTF_ALIGNED = 일봉 추세 ∧ 주봉 추세 동시 상승(higher-TF 합치 = 가짜 신호 감소, 승률 향상).
    합치하지 않으면(DAILY_ONLY/NONE) EVALUATED_FALSE — 추세 합치는 다른 setup을 강화하는 CONTEXT
    필터이지 그 자체로 진입 thesis가 아니므로 playbook/activation/key_levels 없이 측정 태그만 emit
    (measure-then-weight, V3 ⑤; close_strength와 동형). 주봉 부족/이력 부족 → UNUSABLE(honest).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("mtf_confluence_engine", "MTF", "NO_DAILY_HISTORY")
    result = compute_mtf_confluence(hist)
    if result is None:
        return _not_evaluated("mtf_confluence_engine", "MTF", "UNUSABLE_DAILY_HISTORY")
    if not result.is_aligned:
        return _evaluated_false("mtf_confluence_engine", "MTF")
    return SpecialistVote(
        engine_name="mtf_confluence_engine",
        family_scores={},
        votes=["MTF_ALIGNED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )
