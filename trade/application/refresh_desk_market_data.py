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

import json
import logging
import re
import threading
from collections.abc import Callable, Iterable
from contextlib import suppress
from dataclasses import dataclass
from datetime import datetime, timedelta
from html import unescape
from pathlib import Path

from trade.infra.desk_source_health_store import DeskSourceHealthStore
from trade.infra.macro_release_store import MacroReleaseStore
from trade.infra.public_figure_store import PublicFigureStore
from trade.observe.market_context.market_context_builder import (
    refresh_market_context_cache_fallback,
)
from trade.observe.orchestration.live_providers import (
    build_board_context_provider,
    build_krx_regime_bar_source,
    build_shared_quote_client_or_none,
)
from trade.observe.providers.kr_earnings_calendar import refresh_kr_earnings_calendar
from trade.observe.providers.linked_ideas import build_linked_ideas
from trade.observe.providers.naver_news import fetch_naver_news
from trade.observe.providers.public_figure_feed import fetch_public_figure_posts
from trade.shared.paths import index_history_cache_path
from trade.shared.market_session import KR_SESSION_COMPLETE, KST
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.env_loader import Settings
from trade.shared.utils.time_utils import market_trading_date, utc_now
from us_trade.observe.providers.official_macro_releases import (
    MacroSourceConfig,
    collect_macro_releases,
)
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
_SOURCE_HEALTH_FILENAME = "desk_source_health.json"
_SOURCE_HEALTH_STORE_FILENAME = "desk_source_health.sqlite3"
_MACRO_STORE_FILENAME = "macro_releases.sqlite3"
_SOURCE_CADENCE_SECONDS = {
    "official_macro": 24 * 60 * 60,
    "us_market_brief": 5 * 60,
    "kr_market_news": 5 * 60,
    "kr_earnings": 5 * 60,
    "kr_market_context": 60,
    "stock_ownership": 15 * 60,
    "public_figures": 10 * 60,
    "open_gap_forecast": 5 * 60,
    "linked_ideas": 5 * 60,
}
_PROJECT_ROOT = Path(__file__).resolve().parents[2]
_PUBLIC_FIGURE_STORE_FILENAME = "public_figure_posts.sqlite3"
_OPEN_GAP_FORECAST_FILENAME = "open_gap_forecast.json"
_LINKED_IDEAS_FILENAME = "linked_ideas.json"
_KR_MARKET_NEWS_FILENAME = "kr_market_news.json"
_KR_MARKET_NEWS_TOPICS = (
    ("KOSPI", "코스피"),
    ("KOSDAQ", "코스닥"),
    ("FX", "환율"),
    ("RATES", "금리"),
    ("SEMICONDUCTOR", "반도체"),
)
_SECRET_TEXT = re.compile(
    r"(?i)\b(api[_-]?key|secret|token|authorization|account_no|bearer)\b(?:\s*[:=]?\s*[^\s,;]+)?"
)


def _redacted_error(exc: Exception) -> str:
    text = f"{type(exc).__name__}: {exc}"[:300]
    return _SECRET_TEXT.sub(lambda match: f"{match.group(1)} [REDACTED]", text)


def refresh_official_macro(
    settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    config = MacroSourceConfig(
        include_supplemental_consensus=settings.get_bool(
            "PUBLIC_MACRO_SUPPLEMENTAL_ENABLED", False
        )
    )
    rows, receipts = collect_macro_releases(now, config)
    MacroReleaseStore(Path(state_dir) / _MACRO_STORE_FILENAME).capture(rows, receipts)
    source_errors = [
        receipt for receipt in receipts
        if receipt.get("status") == "ERROR" and not receipt.get("event_id")
    ]
    return {
        "status": "PARTIAL" if source_errors else "OK",
        "row_count": len(rows),
        "last_success_at": now.isoformat(),
        "rows": rows,
        "source_errors": [str(receipt.get("source") or "UNKNOWN") for receipt in source_errors],
    }


def refresh_stock_ownership(
    _settings: Settings,
    _state_dir: str | Path,
    *,
    symbols: Iterable[str],
    now: datetime,
) -> dict[str, object]:
    """Register the durable input population; Surface export performs the read-only join.

    DART/SEC facts already belong to CompanyAnalysis and the derivative provider already has a
    bounded 15-minute cache.  This axis intentionally performs no second network collection.
    """
    return {
        "status": "OK",
        "row_count": len(_unique_symbols(symbols)),
        "last_success_at": now.isoformat(),
    }


def refresh_kr_market_news(
    settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """Collect a bounded KR market-impact feed using the existing Naver News contract.

    This is deliberately separate from per-symbol news velocity: the Desk needs broad index,
    FX, rates and semiconductor context even when no current scan candidate mentions it.  Missing
    credentials keep the last durable cache and are surfaced as unavailable; partial topic failure
    never erases successful rows.
    """
    path = Path(state_dir) / _KR_MARKET_NEWS_FILENAME
    existing = None
    with suppress(OSError, ValueError, TypeError):
        existing = json.loads(path.read_text(encoding="utf-8"))
    client_id = settings.get("NAVER_CLIENT_ID", "").strip()
    client_secret = settings.get("NAVER_CLIENT_SECRET", "").strip()
    if not client_id or not client_secret:
        return {
            "status": "UNAVAILABLE_NO_CREDENTIALS",
            "row_count": len((existing or {}).get("rows") or []),
        }

    rows: list[dict[str, object]] = []
    failed_topics: list[str] = []
    for topic, query in _KR_MARKET_NEWS_TOPICS:
        try:
            articles = fetch_naver_news(
                query,
                client_id=client_id,
                client_secret=client_secret,
                display=30,
            )
        except Exception:
            failed_topics.append(topic)
            continue
        for article in articles:
            title = re.sub(r"<[^>]+>", "", unescape(article.title or "")).strip()
            if not title:
                continue
            # The per-symbol provider permits a financially worded description-only match.  That
            # is useful for company velocity but too noisy for broad terms (for example a crypto
            # headline whose body merely mentions rates).  Market topics must occur in the title.
            if re.sub(r"\s+", "", query).casefold() not in re.sub(
                r"\s+", "", title
            ).casefold():
                continue
            rows.append({
                "market": "KR",
                "topic": topic,
                "title": title[:300],
                "url": article.url if isinstance(article.url, str) else "",
                "published_at": article.pub_date.isoformat(),
                "source": "Naver News Search",
            })
    if not rows and failed_topics:
        raise RuntimeError(
            f"KR market news fetch failed for {len(failed_topics)}/{len(_KR_MARKET_NEWS_TOPICS)} topics"
        )

    rows.sort(key=lambda row: str(row.get("published_at") or ""), reverse=True)
    deduped: list[dict[str, object]] = []
    seen: set[str] = set()
    for row in rows:
        key = str(row.get("url") or row.get("title") or "").strip().lower()
        if not key or key in seen:
            continue
        seen.add(key)
        deduped.append(row)
        if len(deduped) >= 80:
            break
    payload = {
        "schema": "kr_market_news.v1",
        "status": "PARTIAL" if failed_topics else ("OK" if deduped else "EMPTY"),
        "generated_at_utc": now.isoformat(),
        "source": "Naver News Search API",
        "topics": [topic for topic, _query in _KR_MARKET_NEWS_TOPICS],
        "failed_topics": failed_topics,
        "rows": deduped,
    }
    write_json(path, payload)
    return {
        "status": payload["status"],
        "row_count": len(deduped),
        "last_success_at": now.isoformat(),
    }


def refresh_public_figures(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    registry = json.loads(
        (_PROJECT_ROOT / "config" / "public_figure_sources.json").read_text(encoding="utf-8")
    )
    if registry.get("schema") != "public_figure_sources.v1":
        raise ValueError("public figure source registry schema mismatch")
    receipt = fetch_public_figure_posts(
        registry.get("sources") or [],
        since=(now - timedelta(days=7)).isoformat(),
        collected_at_utc=now.isoformat(),
    )
    PublicFigureStore(Path(state_dir) / _PUBLIC_FIGURE_STORE_FILENAME).capture(receipt.posts)
    return {
        "status": "PARTIAL" if receipt.errors else "OK",
        "row_count": len(receipt.posts),
        "last_success_at": now.isoformat(),
        "errors": [error.code for error in receipt.errors],
    }


def refresh_open_gap_forecast(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """Materialize an honest blank until a 60-session model receipt is available."""
    path = Path(state_dir) / _OPEN_GAP_FORECAST_FILENAME
    existing = None
    with suppress(OSError, ValueError, TypeError):
        existing = json.loads(path.read_text(encoding="utf-8"))
    if isinstance(existing, dict) and existing.get("schema") == "open_gap_forecast.v1":
        return {
            "status": str(existing.get("status") or "UNAVAILABLE"),
            "row_count": 1 if existing.get("forecast_pct") is not None else 0,
        }
    payload = {
        "schema": "open_gap_forecast.v1",
        "status": "UNAVAILABLE_NO_APPROVED_MODEL",
        "as_of": now.isoformat(),
        "authority": "OBSERVE_ONLY",
        "forecast_pct": None,
        "interval_low": None,
        "interval_high": None,
        "prob_gap_up": None,
        "inputs_used": {},
        "excluded_inputs": {},
        "blank_reason": "60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다.",
    }
    write_json(path, payload)
    return {"status": payload["status"], "row_count": 0}


def refresh_linked_ideas(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    registry = json.loads(
        (_PROJECT_ROOT / "config" / "linked_asset_registry.json").read_text(encoding="utf-8")
    )
    payload = build_linked_ideas(registry, series={})
    payload["as_of"] = now.isoformat()
    write_json(Path(state_dir) / _LINKED_IDEAS_FILENAME, payload)
    return {"status": payload["status"], "row_count": len(payload["rows"])}


def _macro_rows(state_dir: Path) -> list[dict[str, object]]:
    path = state_dir / _MACRO_STORE_FILENAME
    if not path.exists():
        return []
    return MacroReleaseStore(path).latest(None, None)


def _write_source_health(
    state_dir: Path, *, cutoff: datetime, store: DeskSourceHealthStore
) -> None:
    write_json(state_dir / _SOURCE_HEALTH_FILENAME, store.snapshot(now=cutoff))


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


def _completed_bar_cursor(cutoff: datetime) -> str:
    """Return the exclusive date cursor expected by the completed-bar source.

    ``build_krx_regime_bar_source`` deliberately fetches dates strictly earlier than its
    argument so an intraday partial bar can never enter the daily cache.  After the KRX closing
    auction, therefore, the correct cursor is the *next* calendar day; before completion it is
    the current KST date.  Weekend cursors naturally include Friday without a trading-calendar
    guess.
    """
    local = cutoff.astimezone(KST)
    cursor = local.date()
    if local.weekday() < 5 and local.time() >= KR_SESSION_COMPLETE:
        cursor += timedelta(days=1)
    return cursor.strftime("%Y%m%d")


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
    refresh_cursor = _completed_bar_cursor(cutoff)
    key = str(state_dir.resolve())
    with _context_lock:
        # The old gate stored the currently cached anchor.  On a post-close Friday that anchor
        # was Thursday, so every later cycle returned before Friday could ever be fetched.  Gate
        # on the exclusive request cursor instead: it changes at 15:30 KST and again on the next
        # calendar day, allowing restart/weekend recovery while keeping one fetch per phase.
        if _context_dates.get(key) == refresh_cursor:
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
                source(refresh_cursor)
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
        _context_dates[key] = refresh_cursor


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
    results: dict[str, object] = {}
    health_store = DeskSourceHealthStore(root / _SOURCE_HEALTH_STORE_FILENAME)

    def isolate(name: str, call: Callable[[], object]) -> object | None:
        if not health_store.claim(name, now=cutoff):
            return None
        attempted.append(name)
        try:
            result = call()
            results[name] = result
            row_count = result.get("row_count") if isinstance(result, dict) else None
            result_status = (
                str(result.get("status") or "OK").upper()
                if isinstance(result, dict)
                else "OK"
            )
            health_store.succeed(
                name,
                now=cutoff,
                cadence_seconds=_SOURCE_CADENCE_SECONDS[name],
                row_count=row_count if isinstance(row_count, int) else None,
                status=result_status,
            )
            return result
        except Exception as exc:  # surface export must continue; receipt keeps the failure visible
            failures[name] = _redacted_error(exc)
            results[name] = None
            health_store.fail(name, now=cutoff, error=failures[name])
            log.warning("desk market refresh %s failed: %r", name, exc)
            return None

    official_result = isolate(
        "official_macro",
        lambda: refresh_official_macro(settings, root, now=cutoff),
    )
    official_rows = (
        official_result.get("rows")
        if isinstance(official_result, dict) and isinstance(official_result.get("rows"), list)
        else _macro_rows(root)
    )
    isolate(
        "us_market_brief",
        lambda: refresh_us_market_brief(
            settings.get("FINNHUB_API_KEY", "") or None,
            root,
            fred_api_key=settings.get("FRED_API_KEY", "") or None,
            now=cutoff,
            official_macro_rows=official_rows,
        ),
    )
    isolate(
        "kr_market_news",
        lambda: refresh_kr_market_news(settings, root, now=cutoff),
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
    isolate(
        "stock_ownership",
        lambda: refresh_stock_ownership(
            settings, root, symbols=symbols, now=cutoff
        ),
    )
    isolate(
        "public_figures",
        lambda: refresh_public_figures(settings, root, now=cutoff),
    )
    isolate(
        "open_gap_forecast",
        lambda: refresh_open_gap_forecast(settings, root, now=cutoff),
    )
    isolate(
        "linked_ideas",
        lambda: refresh_linked_ideas(settings, root, now=cutoff),
    )
    _write_source_health(root, cutoff=cutoff, store=health_store)
    return MarketDataRefreshReceipt(tuple(attempted), failures)


__all__ = [
    "MarketDataRefreshReceipt",
    "refresh_desk_market_data",
    "refresh_kr_market_news",
    "refresh_linked_ideas",
    "refresh_official_macro",
    "refresh_open_gap_forecast",
    "refresh_public_figures",
    "refresh_stock_ownership",
]
