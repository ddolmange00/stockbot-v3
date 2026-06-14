"""SSOT for the ANALYSIS UNIT of each engine_vote tag — which tags are PER_STOCK (within-day
stratifiable) vs DAY_LEVEL / FILE_LEVEL (not). Measure-first infrastructure, trade-inert.

WHY THIS EXISTS: the day-stratified edge test (``tag_day_stratified.compute_tag_stratified``) is valid
ONLY for tags whose value varies BETWEEN stocks on the SAME day — it builds a within-day treatment-vs-
control 2x2. A market-wide DAY_LEVEL signal (market breadth, regime) is identical on every candidate that
day, so it has no within-day contrast and must NOT be routed through the stratified test as if per-stock.

The codebase already enforces the invariant at the PRODUCER: market breadth is consumed at SCAN level and
is DELIBERATELY NOT a per-candidate engine_vote (breadth.py NOTE, a prior Codex MAJOR — a market-wide
regime as a per-candidate tag would create the exact day-clustered anti-conservative binomial we avoid).
RG-M1 market_regime lives on file-level ``provenance``, also not an engine_vote. So in practice every tag
that reaches ``CandidateTagRecord.tags`` is per-stock. This registry makes that EXPLICIT (the curated
measurement family — no blind "measure every string from the data") and is drift-guarded by a test.

DEFERRED FAMILY (per-stock, SHOULD join this registry — not yet enumerated here): chart-pattern detector
tags (specialists/adapters, ``*_DETECTED`` / breakout votes — 16+) and the structural specialists (VCP,
Connors RSI2, Anchored VWAP, MTF, cup-handle, gap-up, pocket-pivot). They live in a different module tree;
add them once each tag constant is confirmed verbatim (원칙 A). ``measure_tag_edges`` accepts any tag set,
so they can be measured by passing them explicitly before they are registered here.
"""
from __future__ import annotations

from v3_discord.scanner.signal_enrichment.flow import (
    TAG_CREDIT_BALANCE_DROP,
    TAG_FOREIGN_BROKER_NET_BUY,
    TAG_FOREIGN_MEMBER_ACCUM,
    TAG_FOREIGN_MEMBER_DISTRIB,
    TAG_SHORT_COVER,
    TAG_SHORT_SURGE,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
)
from v3_discord.scanner.signal_enrichment.fundamentals import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_WARN_RISK,
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
    TAG_SUE_DRIFT,
    TAG_SUE_PREMIUM,
)
from v3_discord.scanner.signal_enrichment.intraday import (
    TAG_EXEC_STRONG_BUY,
    TAG_EXEC_STRONG_SELL,
    TAG_INTRADAY_ABOVE_VWAP,
    TAG_INTRADAY_ORB_BREAKOUT,
    TAG_INTRADAY_VWAP_RECLAIM,
    TAG_OBI_ASK_HEAVY,
    TAG_OBI_BID_HEAVY,
)
from v3_discord.scanner.signal_enrichment.momentum import (
    TAG_DYNAMIC_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER,
    TAG_RS_LAGGARD,
    TAG_RS_LEADER,
    TAG_SECTOR_LAGGING,
    TAG_SECTOR_LEADING,
)
from v3_discord.scanner.signal_enrichment.news import TAG_NEWS_VELOCITY

# Family groupings (for the edge table). NOTE: this is the producing DOMAIN, NOT a bullish/bearish verdict
# — direction is NOT pre-judged here (that is the very "plausible score" anti-pattern measure-first
# rejects). A tag's direction is READ from its measured treat-vs-control rate, never asserted.
MOMENTUM_TAGS: tuple[str, ...] = (
    TAG_SECTOR_LEADING, TAG_SECTOR_LAGGING,
    TAG_RS_LEADER, TAG_RS_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER, TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER, TAG_DYNAMIC_MOMENTUM_LAGGARD,
)
FLOW_TAGS: tuple[str, ...] = (
    TAG_FOREIGN_BROKER_NET_BUY, TAG_FOREIGN_MEMBER_ACCUM, TAG_FOREIGN_MEMBER_DISTRIB,
    TAG_SUPPLY_STREAK, TAG_SUPPLY_ACCEL,
    TAG_SHORT_COVER, TAG_SHORT_SURGE, TAG_CREDIT_BALANCE_DROP,
)
FUNDAMENTAL_TAGS: tuple[str, ...] = (
    TAG_FUND_QUALITY_STRONG, TAG_FUND_QUALITY_WEAK,
    TAG_SUE_PREMIUM, TAG_SUE_DRIFT,
    TAG_DISCLOSURE_BLOCK_RISK, TAG_DISCLOSURE_WARN_RISK, TAG_DISCLOSURE_CLEAR,
)
NEWS_TAGS: tuple[str, ...] = (TAG_NEWS_VELOCITY,)
# microstructure tags: present in INTRADAY scans, mostly ABSENT from look-ahead-safe premarket candidate
# files (the verdict load gate excludes post-09:00 files). Registered for completeness; expect frequent
# all_days_zero_treatment until intraday measurement data accrues.
INTRADAY_MICRO_TAGS: tuple[str, ...] = (
    TAG_INTRADAY_ORB_BREAKOUT, TAG_INTRADAY_VWAP_RECLAIM, TAG_INTRADAY_ABOVE_VWAP,
    TAG_EXEC_STRONG_BUY, TAG_EXEC_STRONG_SELL,
    TAG_OBI_BID_HEAVY, TAG_OBI_ASK_HEAVY,
)

_FAMILY_GROUPS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("momentum", MOMENTUM_TAGS),
    ("flow", FLOW_TAGS),
    ("fundamental", FUNDAMENTAL_TAGS),
    ("news", NEWS_TAGS),
    ("intraday_micro", INTRADAY_MICRO_TAGS),
)

# tag -> producing family (deterministic; the first group that lists the tag wins — groups are disjoint).
TAG_FAMILY: dict[str, str] = {
    tag: family for family, tags in _FAMILY_GROUPS for tag in tags
}

# the curated PER_STOCK measurement family, in family/registry order (deterministic, de-duplicated).
PER_STOCK_TAGS: tuple[str, ...] = tuple(TAG_FAMILY.keys())


def family_of(tag: str) -> str:
    """Producing family for a registered tag, or 'unregistered' (caller passed an off-registry tag)."""
    return TAG_FAMILY.get(tag, "unregistered")
