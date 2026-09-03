"""KrxMarketBreadthProvider — live data source for market breadth (V2 breadth_engine port).

Wires the PURE breadth math in :mod:`trade.observe.market_context.market_breadth`
(``compute_market_breadth``) to a live KRX data source. Computes ONE MarketBreadthSnapshot per
scan over the WHOLE-market completed-session snapshot — the MarketBreadthProvider seam in
``signal_enrichment`` (``get_market_breadth``, no symbol arg). scan_orchestrator reads it ONCE per
scan and logs it as scan-level CONTEXT (it is NOT a per-candidate engine_vote).

Data-sourcing decisions:

- **whole market, not the tradeable subset**: breadth measures the ENTIRE tape (advance/decline
  across all names, top-N cap concentration), so it self-sources the full per-ticker snapshot via
  ``krx_ohlcv.fetch_ohlcv_by_ticker`` (one call per submarket → open/close/market_cap for every
  listed name) rather than the cap-filtered scanner universe. This is the correct breadth scope
  (a narrow rally is precisely "the index rises while most of the ~2700 names fall"). Since DK-18
  S8-b that snapshot is KRX Open API first, local archive second — no KRX login, no pykrx.
- **source provenance is reported, not hidden**: ``MarketBreadthSnapshot.health`` is a 4-value
  regime enum (STRONG/NORMAL/WEAK/DETERIORATING) consumed as a label, so the data source must NOT
  be smuggled into it. Instead the provider exposes ``source_provenance`` (per-submarket source +
  archive as-of + stale flag) and logs it with the built snapshot, so a scan that ran on a stale
  EOD archive is visibly different from one that ran on the live API.
- **look-ahead gate**: anchored to ``latest_completed_date`` (a COMPLETED session). The snapshot is
  the latest completed session's open/close — no forming bar.
- **fail-soft**: a fetch raising / empty for any submarket → snapshot None (breadth tag omitted for
  the whole scan, honest — never a fabricated regime). Sub-min-members → None (market_breadth).
  A confirmed non-trading day also yields an empty snapshot → None; that is correct (there is no
  tape to measure) and it stays distinguishable in the provenance (``NON_TRADING_DAY``).
- **lazy build-once**: computed on the FIRST lookup and cached for the provider's lifetime (one
  scan run). Self-sourcing like ``build_sector_rs_provider``.

Role boundary: this module only produces the snapshot. It has ZERO ranking weight and
is NOT a per-candidate tag — a market-wide regime would otherwise be auto-promoted by the per-tag
verdict/improvement loop as a per-stock selection edge (it's market TIMING, day-clustered). So
scan_orchestrator consumes it ONCE per scan and logs ``snapshot.health`` as scan-level CONTEXT only.

Pure-ish: depends only on engine/shared/ + scanner siblings + the injected fetch callable. No network at
import; the fetch accepts an injected function so unit tests run with no I/O. The live default
fetcher needs no session — only the Open API key configured once at boot
(``krx_ohlcv.configure_daily_source``), and it degrades to the local archive without one.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass

from trade.observe.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    MarketBreadthSnapshot,
    compute_market_breadth,
)
from trade.observe.providers.krx_ohlcv import (
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_by_ticker_with_source,
)
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

# candidate-schema market → 하위시장 (다른 provider와 동형).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# Snapshot fetch callable: (date_yyyymmdd, submarket) -> {ticker: OhlcvSnapshotRow}.
SnapshotFetch = Callable[[str, str], dict[str, OhlcvSnapshotRow]]


@dataclass(frozen=True)
class BreadthSourceProvenance:
    """이 breadth 스냅샷이 어떤 소스에서 나왔는지 — health(4값 enum)를 오염시키지 않는 별도 축.

    ``sources`` = 하위시장별 출처(``KRX_OPENAPI``/``LOCAL_ARCHIVE``/``NON_TRADING_DAY``/``INJECTED``).
    ``asof`` = 그 값들이 대표하는 최신 거래일(아카이브면 아카이브 커버리지 끝) 중 **가장 오래된** 것.
    ``stale`` = 하나라도 라이브 1차가 아니면 True(운영 화면·로그가 '어제 데이터로 판정했다'를 볼 수 있게).
    """

    sources: tuple[str, ...]
    asof: str | None
    stale: bool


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
        self._injected_fetch = snapshot_fetch is not None
        self._snapshot: MarketBreadthSnapshot | None = None
        self._provenance: BreadthSourceProvenance | None = None
        self._built = False

    def get_market_breadth(self) -> MarketBreadthSnapshot | None:
        if not self._built:
            self._snapshot = self._build()
            self._built = True
        return self._snapshot

    @property
    def source_provenance(self) -> BreadthSourceProvenance | None:
        """마지막 build 의 소스 출처. build 전이거나 fetch 가 실패했으면 None.

        소비자(스캔 로그·소스 헬스 카드)가 "라이브 API 로 판정했나, 어제 아카이브로 판정했나"를
        구분할 수 있게 하는 유일한 축이다 — ``MarketBreadthSnapshot.health`` 는 regime 라벨이라
        여기에 출처를 섞으면 그 enum 을 소비하는 쪽이 전부 깨진다.
        """
        return self._provenance

    def _build(self) -> MarketBreadthSnapshot | None:
        """Whole-market completed snapshot → MarketBreadthSnapshot. Fetch failure / any-submarket-empty → None."""
        rows: dict[str, OhlcvSnapshotRow] = {}
        sources: list[str] = []
        asofs: list[str] = []
        stale = False
        for sub in self._submarkets:
            try:
                if self._injected_fetch:
                    sub_rows = self._snapshot_fetch(self._latest, sub)
                    sources.append("INJECTED")
                else:
                    fetched = fetch_ohlcv_by_ticker_with_source(self._latest, sub)
                    sub_rows = fetched.rows
                    sources.append(fetched.source)
                    stale = stale or fetched.stale
                    if fetched.asof:
                        asofs.append(fetched.asof)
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
        self._provenance = BreadthSourceProvenance(
            sources=tuple(sources), asof=min(asofs) if asofs else None, stale=stale
        )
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
                # 소스 출처는 health 와 **분리된 필드**로 남긴다(라벨 오염 금지·§3-O 조용한 폴백 방지).
                "source": "+".join(self._provenance.sources) if self._provenance else None,
                "source_asof": self._provenance.asof if self._provenance else None,
                "source_stale": self._provenance.stale if self._provenance else None,
            },
        )
        return snapshot


__all__ = ["BreadthSourceProvenance", "KrxMarketBreadthProvider"]
