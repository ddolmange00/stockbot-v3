"""Route classified candidates to specialist engines."""
from __future__ import annotations

from v3_discord.scanner.models import ClassifiedCandidate

# Stage-2 type-routed specialist 엔진 매핑 — ⚠️ 현재 이 8개는 전부 specialist_runner._ENGINES에
# 미등록(stub)이라, route 하면 candidate마다 NOT_IMPLEMENTED:* 노이즈만 emit한다(A4: 후보 품질
# 감사에서 적발). 실제 패턴 검출은 _DAILY_STRUCTURE_ENGINES(일봉)+enrich_intraday(분봉 ORB/VWAP)가
# 수행하고, candidate_type 자체는 classifier가 부여해 trader activation(activation_policy)으로 흐른다
# (이 stub 엔진 경유 아님). 따라서 route()는 이 맵을 호출하지 않는다 — 엔진이 Stage-2에서 _ENGINES에
# 실제 등록되면 그때 route에 재배선(미구현 stub로 candidate engine_votes/tag_verdict 오염 금지, 원칙 D).
_STAGE2_TYPE_TO_ENGINES: dict[str, list[str]] = {
    "INTRADAY_MOMENTUM": ["momentum_engine"],
    "INTRADAY_ORB": ["orb_engine"],
    "INTRADAY_VWAP": ["vwap_engine"],
    "GAP_FOLLOW": ["gap_engine"],
    "SWING_BREAKOUT": ["swing_breakout_engine"],
    "SWING_PULLBACK": ["swing_pullback_engine"],
    "SWING_TREND": ["swing_trend_engine"],
    "EVENT_DRIVEN": ["event_engine"],
}

# Always run: liquidity + market regime + close strength(SCAN-9 soft tag, 측정후가중) regardless of type
_ALWAYS_RUN = ["liquidity_engine", "regime_engine", "close_strength_engine"]

# Daily-structure archetype detectors. These read completed daily history rather than the
# intraday candidate_type, so they are NOT type-routed — they run for any scout-passed
# candidate where a daily-history provider was WIRED (attempted), regardless of whether
# history actually arrived. Gating on "attempted" (not merely "history present") keeps
# behavior unchanged when no provider is wired (no NOT_EVALUATED spam per symbol), while a
# wired-but-empty fetch still surfaces an honest NO_DAILY_HISTORY vote and a present-but-
# unusable history surfaces UNUSABLE_DAILY_HISTORY — missing data never reads as "no pattern".
_DAILY_STRUCTURE_ENGINES = [
    "trend_state_engine",  # S1: per-stock 추세 cohort 분류축(always-tag, family 무접촉)
    "reversal_confirmation_engine",  # S4: falling-knife/반전확정 cohort 분류축(always-tag)
    "vcp_engine",
    "oversold_reversal_engine",
    "gapdown_reclaim_engine",
    "gap_up_continuation_engine",
    "momentum_breakout_engine",
    "pocket_pivot_engine",
    "bb_squeeze_engine",
    "ttm_squeeze_engine",
    "volume_money_surge_engine",
    "volume_dryup_engine",
    "pullback_52w_engine",
    "tail_reversion_engine",
    "connors_rsi_engine",
    "anchored_vwap_engine",
    "mtf_confluence_engine",
]


def route(classified: ClassifiedCandidate) -> list[str]:
    """Return deduplicated list of specialist engine names to run.

    type-routed Stage-2 엔진(_STAGE2_TYPE_TO_ENGINES)은 전부 미등록 stub이라 route하지 않는다
    (A4: NOT_IMPLEMENTED:* 노이즈로 candidate engine_votes/tag_verdict를 오염시키지 않음). 실제
    검출은 always-run + daily-structure 엔진 + (분봉)enrich_intraday가 수행. candidate_type은 여전히
    classifier가 부여해 trader activation으로 흐른다(이 stub 경유 아님). 엔진 실구현 시 재배선.
    """
    engines: list[str] = list(_ALWAYS_RUN)
    if classified.daily_history_attempted or classified.completed_daily_history is not None:
        for engine in _DAILY_STRUCTURE_ENGINES:
            if engine not in engines:
                engines.append(engine)
    return engines
