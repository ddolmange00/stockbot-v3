"""Shared pre-refresh for every producer of ``surface_snapshot``.

The trade runner and the desk-only analysis worker used to prepare different inputs before
exporting the same surface contract.  This module owns that preparation sequence so an app-only
session and a runner-owned session publish the same market-data meaning.  Every axis is isolated:
one provider failure is recorded in the receipt and cannot suppress the remaining axes or the
subsequent surface export.

Order capability is structurally absent.  Dependencies are public/read-only market clients already
used by the project: Finnhub/FRED, DART, and the KIS quote-only index source.
"""
from __future__ import annotations

import logging
import threading
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from trade.observe.market_context.market_context_builder import (
    refresh_market_context_cache_fallback,
)
from trade.observe.orchestration.live_providers import (
    build_board_context_provider,
    build_krx_regime_bar_source,
    build_shared_quote_client_or_none,
)
from trade.observe.providers.kr_earnings_calendar import refresh_kr_earnings_calendar
from trade.shared.paths import index_history_cache_path
from trade.shared.utils.env_loader import Settings
from trade.shared.utils.time_utils import market_trading_date, utc_now
from us_trade.observe.us_market_brief import refresh_us_market_brief

log = logging.getLogger(__name__)

MarketContextRefresh = Callable[[datetime], object]


@dataclass(frozen=True)
class MarketDataRefreshReceipt:
    attempted: tuple[str, ...]
    failures: dict[str, str]


_context_lock = threading.Lock()
_context_sources: dict[str, dict[str, object]] = {}
_context_dates: dict[str, str] = {}
_context_clients: dict[str, object | None] = {}


def _latest_completed_anchor(state_dir: Path, cutoff: datetime) -> str | None:
    """현재 지수 캐시에 존재하는 거래일 중 최신 완료세션을 고른다."""
    from trade.observe.market_context.krx_index_history import load_cache
    from trade.shared.market_session import latest_completed_session

    dates = set()
    for market in ("KOSPI", "KOSDAQ"):
        for raw in load_cache(index_history_cache_path(market, state_dir)):
            try:
                dates.add(datetime.strptime(raw, "%Y%m%d").date())
            except (TypeError, ValueError):
                continue
    completed = latest_completed_session(cutoff, dates)
    return completed.strftime("%Y%m%d") if completed is not None else None


def _unique_symbols(symbols: Iterable[str]) -> list[str]:
    seen: set[str] = set()
    result: list[str] = []
    for raw in symbols:
        symbol = str(raw or "").strip().upper()
        if symbol and symbol not in seen:
            seen.add(symbol)
            result.append(symbol)
    return result


def _refresh_completed_index_context(
    settings: Settings,
    state_dir: Path,
    cutoff: datetime,
) -> None:
    """Refresh completed KOSPI/KOSDAQ bars before rebuilding the fallback context.

    The once-per-KR-date gate is committed only after both index sources and the fallback builder
    return.  A transient error therefore retries on the next surface cycle instead of freezing the
    failed date for the process lifetime.
    """
    trading_date = market_trading_date("KR", cutoff)
    key = str(state_dir.resolve())
    with _context_lock:
        existing_anchor = _latest_completed_anchor(state_dir, cutoff)
        if existing_anchor is not None and _context_dates.get(key) == existing_anchor:
            return
        if key not in _context_clients:
            _context_clients[key] = build_shared_quote_client_or_none(settings)
        client = _context_clients[key]
        sources = _context_sources.get(key)
        if sources is None:
            sources = {
                market: build_krx_regime_bar_source(
                    settings,
                    cache_path=index_history_cache_path(market, state_dir),
                    market=market,
                    idx_name=name,
                    max_fetch_per_call=5,
                    client=client,
                )
                for market, name in {"KOSPI": "코스피", "KOSDAQ": "코스닥"}.items()
            }
            _context_sources[key] = sources
        for source in sources.values():
            if callable(source):
                source(trading_date.replace("-", ""))
        anchor = _latest_completed_anchor(state_dir, cutoff)
        provider = (
            build_board_context_provider(
                latest_completed_date=anchor,
                market="KR",
                client=client,
                state_dir=state_dir,
            )
            if anchor is not None
            else None
        )
        refresh_market_context_cache_fallback(
            state_dir,
            now=cutoff,
            board_context_provider=provider,
        )
        if anchor is not None:
            _context_dates[key] = anchor


def refresh_desk_market_data(
    settings: Settings,
    *,
    state_dir: str | Path,
    earnings_symbols: Iterable[str],
    now: datetime | None = None,
    market_context_refresh: MarketContextRefresh | None = None,
) -> MarketDataRefreshReceipt:
    """Refresh every shared surface input and return per-axis failures.

    Provider functions already implement durable same-day caches.  Calling this coordinator on each
    surface cycle is therefore cheap after the first successful refresh and removes caller-specific
    scheduling semantics.
    """
    cutoff = now or utc_now()
    root = Path(state_dir)
    symbols = _unique_symbols(earnings_symbols)
    attempted: list[str] = []
    failures: dict[str, str] = {}

    def isolate(name: str, call: Callable[[], object]) -> None:
        attempted.append(name)
        try:
            call()
        except Exception as exc:  # surface export must continue; receipt keeps the failure visible
            failures[name] = f"{type(exc).__name__}: {exc}"[:300]
            log.warning("desk market refresh %s failed: %r", name, exc)

    isolate(
        "us_market_brief",
        lambda: refresh_us_market_brief(
            settings.get("FINNHUB_API_KEY", "") or None,
            root,
            fred_api_key=settings.get("FRED_API_KEY", "") or None,
            now=cutoff,
        ),
    )
    isolate(
        "kr_earnings",
        lambda: refresh_kr_earnings_calendar(
            settings.get("DART_API_KEY", "") or None,
            symbols,
            root,
            now=cutoff,
        ),
    )
    context_call = market_context_refresh or (
        lambda moment: _refresh_completed_index_context(settings, root, moment)
    )
    isolate("kr_market_context", lambda: context_call(cutoff))
    return MarketDataRefreshReceipt(tuple(attempted), failures)


__all__ = ["MarketDataRefreshReceipt", "refresh_desk_market_data"]
