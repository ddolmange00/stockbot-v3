"""시장 폭(market breadth) SCAN-LEVEL seam (per-candidate vote 아님 — 아래 NOTE).

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from typing import Protocol, runtime_checkable

from stockbot.market_data.market_context.market_breadth import MarketBreadthSnapshot


@runtime_checkable
class MarketBreadthProvider(Protocol):
    """Market-WIDE breadth seam (SCAN-LEVEL, no symbol arg). The live adapter computes the
    MarketBreadthSnapshot ONCE per scan over the whole-market snapshot; scan_orchestrator reads it
    ONCE and logs it as scan-level context (it is NOT a per-candidate engine_vote — a market-wide
    regime must not enter per-tag promotion). None = breadth not measurable / not wired (omit)."""

    def get_market_breadth(self) -> MarketBreadthSnapshot | None:
        ...


# NOTE: market breadth is consumed at SCAN LEVEL, NOT as a per-candidate engine_vote (Codex MAJOR).
# A market-wide regime is identical on every candidate of a scan; emitting it as an engine_vote tag
# would let tag_verdict/improvement_loop treat a market-TIMING regime as a per-stock SELECTION edge
# (day-clustered, anti-conservative binomial). So scan_orchestrator reads
# ``MarketBreadthProvider.get_market_breadth()`` ONCE per scan and logs ``snapshot.health`` as
# scan-level context — there is deliberately NO breadth vote/enrich helper here (it would be the
# very per-candidate tag we want to avoid). The provider + pure ``compute_market_breadth`` math stay
# (reused by the scan-level seam); only the per-candidate funnel attachment is intentionally absent.
