"""Route classified candidates to specialist engines."""
from __future__ import annotations

from v3_discord.scanner.models import ClassifiedCandidate

_TYPE_TO_ENGINES: dict[str, list[str]] = {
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
    """Return deduplicated list of specialist engine names to run."""
    engines: list[str] = list(_ALWAYS_RUN)
    for ctype in classified.candidate_types:
        for engine in _TYPE_TO_ENGINES.get(ctype, []):
            if engine not in engines:
                engines.append(engine)
    if classified.daily_history_attempted or classified.completed_daily_history is not None:
        for engine in _DAILY_STRUCTURE_ENGINES:
            if engine not in engines:
                engines.append(engine)
    return engines
