"""Market breadth — market-WIDE internals regime (V2 breadth_engine.py port).

ONE value per scan (not per-stock): "is the tape broad or is it a narrow, top-heavy rally?".
Ported from V2's pure ``BreadthEngine``: advance/decline ratio + top-N market-cap concentration
→ a 4-level health classification (STRONG / NORMAL / WEAK / DETERIORATING). Grounded in the
fake-rally / breadth-divergence literature (Zweig advance-decline; a narrow cap-weighted rally
with few advancers is fragile).

What V3 can source CLEANLY (원칙 A — no fabrication):
  * advance/decline: per-bar direction (close vs open) over the day's universe snapshot —
    a clean fact already in every BarData. (V2 used adv/dec counts injected by a caller; V3
    derives them from the snapshot it already has.)
  * top-N concentration: share of total market cap held by the N largest names (market_cap_krw
    is in the universe snapshot). High concentration = mega-cap-driven = narrow.

What is HONESTLY OMITTED (not fabricated): new-high/new-low counts and the equal-weight-vs-
cap-weight return need per-stock 52-week history / index returns for the WHOLE ~2700-name
universe, which V3 does not fetch at universe scope (only scout-passed names get daily history).
Rather than invent them, those V2 inputs are dropped.

⚠️ This is a REDUCED classification, NOT a faithful 1:1 of V2 (Codex MAJOR honesty fix): V2's
``_classify_health`` makes STRONG require ``ad_ratio>=2.0 AND new-high dominance`` and makes
DETERIORATING require ``top10 influence AND equal-weight underperformance``. With NH/NL and EWI
unavailable, V3's STRONG keys on A/D alone and DETERIORATING keys on cap-concentration + sub-normal
A/D (a structurally-equivalent narrow-rally signal, but the exact V2 gates are NOT reproduced).
The intent (broad vs narrow tape) is preserved; the precise multi-input V2 thresholds are not.

Pure: no I/O. The universe snapshot → ``BreadthMember`` mapping lives in
``krx_breadth_provider.py`` (builds members once per scan from the BarData the funnel already has).

SCAN-LEVEL, NOT a per-candidate tag (Codex MAJOR): a market-wide regime is the SAME on every
candidate in a scan, so its per-candidate Track2 lift is undefined (like the BOK macro tag) — and
worse, emitting it as an ``engine_votes`` tag would let tag_verdict/improvement_loop auto-promote a
market-TIMING regime as a per-stock SELECTION edge (day-clustered, anti-conservative). So the funnel
consumes this ONCE per scan and logs ``snapshot.health`` as scan-level CONTEXT (scan_orchestrator) —
it is NEVER attached to a candidate's engine_votes. No magic absolute regime score: the A/D and
concentration cuts are the V2 thresholds, kept in :class:`MarketBreadthParams` (recalibratable).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Literal

BreadthHealth = Literal["STRONG", "NORMAL", "WEAK", "DETERIORATING"]


@dataclass(frozen=True)
class MarketBreadthParams:
    """Breadth thresholds (V2 BreadthEngine class constants). All overridable."""

    ad_strong: float = 2.0          # adv/dec >= → strong breadth
    ad_normal: float = 1.2          # adv/dec >= → normal
    ad_weak: float = 0.8            # adv/dec <= → weak
    top_n_concentration: int = 10   # the N largest names define concentration
    concentration_pct_max: float = 40.0   # top-N cap share >= → top-heavy
    min_members: int = 20           # below this, breadth is not measurable (honest None)

    def __post_init__(self) -> None:
        if not (0 < self.ad_weak < self.ad_normal < self.ad_strong):
            raise ValueError("require 0 < ad_weak < ad_normal < ad_strong")
        if self.top_n_concentration < 1:
            raise ValueError("top_n_concentration must be >= 1")
        if not (0.0 < self.concentration_pct_max <= 100.0):
            raise ValueError("concentration_pct_max must be in (0, 100]")
        if self.min_members < 1:
            raise ValueError("min_members must be >= 1")


@dataclass(frozen=True)
class BreadthMember:
    """One universe member's breadth inputs for the day (from the BarData snapshot)."""

    symbol: str
    open: float
    close: float
    market_cap_krw: float


@dataclass(frozen=True)
class MarketBreadthSnapshot:
    advance_count: int
    decline_count: int
    unchanged_count: int
    advance_decline_ratio: float
    top_n_concentration_pct: float | None  # None = no usable market caps (UNMEASURABLE, not 0.0)
    member_count: int
    health: BreadthHealth
    is_bullish: bool      # STRONG breadth
    is_bearish: bool      # WEAK or DETERIORATING breadth


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _classify_health(
    ad_ratio: float, concentration_pct: float | None, params: MarketBreadthParams
) -> BreadthHealth:
    """V2 _classify_health subset (A/D + concentration only; new-high/low dropped, honest).

    Top-heavy override first: high top-N concentration + sub-normal breadth = DETERIORATING
    (a cap-weighted index that rises on a handful of mega-caps while most names lag). When
    ``concentration_pct`` is None (no usable market caps — UNMEASURABLE, not 0), the top-heavy
    override is skipped (narrowness cannot be asserted without cap data) and health keys on A/D alone.
    """
    if (
        concentration_pct is not None
        and concentration_pct >= params.concentration_pct_max
        and ad_ratio < params.ad_normal
    ):
        return "DETERIORATING"
    if ad_ratio >= params.ad_strong:
        return "STRONG"
    if ad_ratio <= params.ad_weak:
        return "WEAK"
    if ad_ratio >= params.ad_normal:
        return "NORMAL"
    return "WEAK"


def compute_market_breadth(
    members: Sequence[BreadthMember], params: MarketBreadthParams | None = None
) -> MarketBreadthSnapshot | None:
    """Universe snapshot → market breadth regime. None if too few usable members (honest).

    advance = close > open, decline = close < open, else unchanged (a clean per-bar fact). A/D
    ratio = adv/dec (or adv if dec==0). Concentration = top-N market caps / total market cap x 100,
    or None when NO member has a usable cap (unmeasurable — never fabricated as 0.0). Non-finite
    open/close drop the member from A/D; non-finite/≤0 cap drops it from concentration.
    """
    p = params or MarketBreadthParams()
    adv = dec = unc = 0
    for m in members:
        if not (_finite(m.open) and _finite(m.close)) or m.open <= 0 or m.close <= 0:
            continue
        if m.close > m.open:
            adv += 1
        elif m.close < m.open:
            dec += 1
        else:
            unc += 1

    usable = adv + dec + unc
    if usable < p.min_members:
        return None

    # F 등록부 항목 'F13-g' (premarket breadth 세션 가드): every usable member unchanged (adv==0 AND
    # dec==0) means the input carries NO session movement (a flat / pre-session-open snapshot). The A/D
    # ratio would be 0.0 → a fabricated WEAK regime (spurious "장전 WEAK"). None is honest — unmeasurable,
    # no advances/declines to read breadth from — mirroring the concentration None-guard below. A whole
    # COMPLETED session having zero advances AND zero declines is not physically reachable, so a normal
    # completed-session snapshot always passes; only degenerate/pre-open flat data trips this.
    if adv == 0 and dec == 0:
        return None

    ad_ratio = (adv / dec) if dec > 0 else (float(adv) if adv > 0 else 0.0)

    caps = sorted(
        (m.market_cap_krw for m in members if _finite(m.market_cap_krw) and m.market_cap_krw > 0),
        reverse=True,
    )
    total_cap = sum(caps)
    if caps and total_cap > 0:
        top_cap = sum(caps[: p.top_n_concentration])
        concentration_pct: float | None = top_cap / total_cap * 100.0
    else:
        # No usable market caps → concentration is UNMEASURABLE. Returning 0.0 would fabricate a
        # "perfectly broad" reading (and mask a cap-data outage); None is honest (Codex audit-2 #6).
        concentration_pct = None

    health = _classify_health(ad_ratio, concentration_pct, p)
    return MarketBreadthSnapshot(
        advance_count=adv,
        decline_count=dec,
        unchanged_count=unc,
        advance_decline_ratio=round(ad_ratio, 3),
        top_n_concentration_pct=(round(concentration_pct, 2) if concentration_pct is not None else None),
        member_count=usable,
        health=health,
        is_bullish=health == "STRONG",
        is_bearish=health in ("WEAK", "DETERIORATING"),
    )


__all__ = [
    "BreadthHealth",
    "BreadthMember",
    "MarketBreadthParams",
    "MarketBreadthSnapshot",
    "compute_market_breadth",
]
