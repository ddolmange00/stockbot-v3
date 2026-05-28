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

# Always run: assess liquidity and market regime regardless of type
_ALWAYS_RUN = ["liquidity_engine", "regime_engine"]


def route(classified: ClassifiedCandidate) -> list[str]:
    """Return deduplicated list of specialist engine names to run."""
    engines: list[str] = list(_ALWAYS_RUN)
    for ctype in classified.candidate_types:
        for engine in _TYPE_TO_ENGINES.get(ctype, []):
            if engine not in engines:
                engines.append(engine)
    return engines
