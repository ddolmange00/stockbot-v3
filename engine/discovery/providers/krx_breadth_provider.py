"""KrxMarketBreadthProvider — live data source for market breadth (V2 breadth_engine port).

Wires the PURE breadth math in :mod:`engine.market_context.market_breadth`
(``compute_market_breadth``) to a live KRX data source. Computes ONE MarketBreadthSnapshot per
scan over the WHOLE-market completed-session snapshot — the MarketBreadthProvider seam in
``signal_enrichment`` (``get_market_breadth``, no symbol arg). scan_orchestrator reads it ONCE per
scan and logs it as scan-level CONTEXT (it is NOT a per-candidate engine_vote).

Data-sourcing decisions:

- **whole market, not the tradeable subset**: breadth measures the ENTIRE tape (advance/decline
  across all names, top-N cap concentration), so it self-sources the full per-ticker snapshot via
  ``krx_ohlcv.fetch_ohlcv_by_ticker`` (one call per submarket → open/close/market_cap for every
  listed name) rather than the cap-filtered scanner universe. This is the correct breadth scope
  (a narrow rally is precisely "the index rises while most of the ~2700 names fall").
- **look-ahead gate**: anchored to ``latest_completed_date`` (a COMPLETED session). The snapshot is
  the latest completed session's open/close — no forming bar.
- **fail-soft**: a fetch raising / empty for any submarket → snapshot None (breadth tag omitted for
  the whole scan, honest — never a fabricated regime). Sub-min-members → None (market_breadth).
- **lazy build-once**: computed on the FIRST lookup and cached for the provider's lifetime (one
  scan run). Self-sourcing like ``build_sector_rs_provider``.

measure-then-weight (V3 ⑤): this module only produces the snapshot. It has ZERO ranking weight and
is NOT a per-candidate tag — a market-wide regime would otherwise be auto-promoted by the per-tag
verdict/improvement loop as a per-stock selection edge (it's market TIMING, day-clustered). So
scan_orchestrator consumes it ONCE per scan and logs ``snapshot.health`` as scan-level CONTEXT only.

Pure-ish: depends only on engine/shared/ + scanner siblings + the injected fetch callable. No network at
import; the fetch accepts an injected function so unit tests run with no I/O. authed KRX session is
a precondition of the live default fetcher (installed once at boot by ``build_live_provider``).
"""
from __future__ import annotations

from collections.abc import Callable

from engine.discovery.providers.krx_ohlcv import OhlcvSnapshotRow, fetch_ohlcv_by_ticker
from engine.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    MarketBreadthSnapshot,
    compute_market_breadth,
)
from engine.shared.utils.logging import get_logger

log = get_logger(__name__)

# candidate-schema market → pykrx 서브마켓 (다른 provider와 동형).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# Snapshot fetch callable: (date_yyyymmdd, pykrx_market) -> {ticker: OhlcvSnapshotRow}.
SnapshotFetch = Callable[[str, str], dict[str, OhlcvSnapshotRow]]


def _submarkets(market: str) -> tuple[str, ...]:
    subs = _MARKET_MAP.get(market)
    if subs is None:
        raise ValueError(
            f"KrxMarketBreadthProvider: unsupported market {market!r} "
            f"(supported: {sorted(_MARKET_MAP)})"
        )
    return subs


class KrxMarketBreadthProvider:
    """Market-wide breadth regime, computed ONCE per scan (scan-level context, no symbol arg).

    Implements MarketBreadthProvider (``get_market_breadth``). Builds the snapshot lazily on the
    first call from the whole-market completed-session OHLC + market-cap, then caches it. A fetch
    failure / sub-min-members → None (breadth omitted, honest).
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        params: MarketBreadthParams | None = None,
        market: str = "KR",
        snapshot_fetch: SnapshotFetch | None = None,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor)."""
        if not (isinstance(latest_completed_date, str) and len(latest_completed_date) == 8
                and latest_completed_date.isdigit()):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        self._latest = latest_completed_date
        self._params = params or MarketBreadthParams()
        self._submarkets = _submarkets(market)
        self._snapshot_fetch: SnapshotFetch = (
            snapshot_fetch if snapshot_fetch is not None else fetch_ohlcv_by_ticker
        )
        self._snapshot: MarketBreadthSnapshot | None = None
        self._built = False

    def get_market_breadth(self) -> MarketBreadthSnapshot | None:
        if not self._built:
            self._snapshot = self._build()
            self._built = True
        return self._snapshot

    def _build(self) -> MarketBreadthSnapshot | None:
        """Whole-market completed snapshot → MarketBreadthSnapshot. Fetch failure / any-submarket-empty → None."""
        rows: dict[str, OhlcvSnapshotRow] = {}
        for sub in self._submarkets:
            try:
                sub_rows = self._snapshot_fetch(self._latest, sub)
            except Exception as exc:
                log.warning(
                    "market_breadth: snapshot fetch failed for %s@%s: %s — breadth tag omitted",
                    sub, self._latest, exc,
                )
                return None
            # 부분시장 결손 가드: 한 submarket이라도 빈 응답이면 None(KOSPI-only breadth가 KR-wide로 둔갑 방지).
            if not sub_rows:
                log.warning(
                    "market_breadth: empty snapshot for submarket %s@%s — breadth tag omitted",
                    sub, self._latest,
                )
                return None
            rows.update(sub_rows)
        if not rows:
            log.warning("market_breadth: empty snapshot for %s — breadth tag omitted", self._latest)
            return None

        members = [
            BreadthMember(
                symbol=ticker,
                open=row.open,
                close=row.close,
                market_cap_krw=row.market_cap_krw,
            )
            for ticker, row in rows.items()
        ]
        snapshot = compute_market_breadth(members, self._params)
        if snapshot is None:
            log.warning(
                "market_breadth: too few usable members for %s — breadth tag omitted", self._latest
            )
            return None
        log.info(
            "market_breadth_built",
            extra={
                "latest_completed": self._latest,
                "members": snapshot.member_count,
                "ad_ratio": snapshot.advance_decline_ratio,
                "concentration_pct": snapshot.top_n_concentration_pct,
                "health": snapshot.health,
            },
        )
        return snapshot


__all__ = ["KrxMarketBreadthProvider"]
