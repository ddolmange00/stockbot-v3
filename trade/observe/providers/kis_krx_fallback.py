"""KRX 차단 시 사용하는 KIS 기반 KR 완료 일봉 seam 구현."""
from __future__ import annotations

import math
import re
from datetime import datetime, timedelta
from pathlib import Path

from trade.observe.feed.kis_daily_records import parse_daily_bars
from trade.observe.market_context.kis_index_records import parse_index_daily_bars
from trade.observe.market_context.krx_index_history import load_cache, save_cache
from trade.observe.providers.krx_ohlcv import OhlcvSnapshotRow
from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

_DAILY_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"
_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"
_KOSPI_ISCD = "0001"
_CACHE_FILE_RE = re.compile(r"^KR_(\d{8})\.json$")
_HTS_AVLS_KRW_UNIT = 100_000_000.0  # KIS hts_avls: 억원


def _number(value: object) -> float | None:
    try:
        parsed = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return parsed if math.isfinite(parsed) else None


class KisKrxFallbackBackend:
    """KrxBarProvider의 세 seam을 KIS와 기존 캐시로 구현한다.

    최초 ``by_ticker`` 요청에서 캐시 멤버십 전체를 종목당 한 번 조회하고, 응답의 모든 날짜를
    메모리의 date-map으로 전치한다. 이후 날짜별 요청은 네트워크를 다시 호출하지 않는다.
    """

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        cache_dir: str | Path,
        index_cache_path: str | Path,
        today_yyyymmdd: str,
        sweep_lookback_days: int = 180,
        max_consecutive_failures: int = 5,
    ) -> None:
        self._client = client
        self._cache_dir = Path(cache_dir)
        self._index_cache_path = Path(index_cache_path)
        self._today = today_yyyymmdd
        self._sweep_start = (
            datetime.strptime(today_yyyymmdd, "%Y%m%d") - timedelta(days=sweep_lookback_days)
        ).strftime("%Y%m%d")
        self._tr_daily = client.config.tr_ids.daily_chart
        self._tr_index = client.config.tr_ids.index_chart
        if max_consecutive_failures < 1:
            raise ValueError("max_consecutive_failures must be >= 1")
        self._max_consecutive_failures = max_consecutive_failures
        self._membership_as_of, self._tickers = self._load_membership()
        self._bars_by_ticker: dict[str, dict[str, DailyBar]] = {}
        self._market_caps: dict[str, float] = {}
        self._by_date: dict[str, dict[str, OhlcvSnapshotRow]] = {}
        self._swept = False
        self._sweep_complete = False
        self._sweep_dates: set[str] = set()
        self._disk_cache = MarketOhlcvCache(self._cache_dir, ("KR",), prefix="KR")

    @property
    def membership_as_of(self) -> str:
        return self._membership_as_of

    @property
    def sweep_complete(self) -> bool:
        """전체 membership 종목이 결손 없이 수집됐는지 반환한다."""
        self._ensure_sweep()
        return self._sweep_complete

    def _load_membership(self) -> tuple[str, tuple[str, ...]]:
        candidates: list[tuple[str, Path]] = []
        for path in self._cache_dir.glob("KR_*.json"):
            match = _CACHE_FILE_RE.match(path.name)
            if match and match.group(1) <= self._today:
                candidates.append((match.group(1), path))
        if not candidates:
            raise RuntimeError("KIS fallback membership cache not found")
        as_of, path = max(candidates, key=lambda item: item[0])
        from trade.shared.utils.atomic_json import read_json_or_none

        payload = read_json_or_none(path)
        bars = payload.get("bars") if isinstance(payload, dict) else None
        if not isinstance(bars, dict) or not bars:
            raise RuntimeError(f"KIS fallback membership cache unusable: {path}")
        tickers = tuple(sorted(t for t in bars if isinstance(t, str) and len(t) == 6 and t.isdigit()))
        if not tickers:
            raise RuntimeError(f"KIS fallback membership cache has no valid tickers: {path}")
        return as_of, tickers

    def _query_stock(self, ticker: str, start: str, end: str) -> list[DailyBar]:
        payload = self._client.query(
            tr_id=self._tr_daily,
            path=_DAILY_PATH,
            params={
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": ticker,
                "FID_INPUT_DATE_1": start,
                "FID_INPUT_DATE_2": end,
                "FID_PERIOD_DIV_CODE": "D",
                "FID_ORG_ADJ_PRC": "0",
            },
        )
        output1 = payload.get("output1")
        if isinstance(output1, dict):
            avls = _number(output1.get("hts_avls"))
            if avls is not None and avls > 0:
                self._market_caps[ticker] = avls * _HTS_AVLS_KRW_UNIT
        return parse_daily_bars(payload)

    def _merge_bars(self, ticker: str, bars: list[DailyBar]) -> None:
        dest = self._bars_by_ticker.setdefault(ticker, {})
        for bar in bars:
            dest[bar.date] = bar

    def _rebuild_date_maps(self) -> None:
        by_date: dict[str, dict[str, OhlcvSnapshotRow]] = {}
        for ticker, dated in self._bars_by_ticker.items():
            cap = self._market_caps.get(ticker)
            if cap is None:
                continue
            for date, bar in dated.items():
                by_date.setdefault(date, {})[ticker] = OhlcvSnapshotRow(
                    ticker=ticker,
                    open=bar.open,
                    high=bar.high,
                    low=bar.low,
                    close=bar.close,
                    volume=bar.volume,
                    market_cap_krw=cap,
                )
        self._by_date = by_date

    def _write_through(self) -> None:
        if not self._sweep_complete:
            return
        for date in self._sweep_dates:
            rows = self._by_date.get(date, {})
            if date < self._today:
                self._disk_cache.store_snapshots(date, rows)

    def _ensure_sweep(self) -> None:
        if self._swept:
            return
        failed = 0
        consecutive_failed = 0
        for ticker in self._tickers:
            try:
                page = self._query_stock(ticker, self._sweep_start, self._today)
            except Exception:
                failed += 1
                consecutive_failed += 1
                if consecutive_failed >= self._max_consecutive_failures:
                    raise RuntimeError(
                        "KIS fallback systemic failure: consecutive symbol queries failed"
                    ) from None
                continue
            if not page or ticker not in self._market_caps:
                failed += 1
                consecutive_failed += 1
                if consecutive_failed >= self._max_consecutive_failures:
                    raise RuntimeError(
                        "KIS fallback systemic failure: consecutive symbol queries unusable"
                    ) from None
                continue
            consecutive_failed = 0
            self._merge_bars(ticker, page)
        self._rebuild_date_maps()
        self._sweep_complete = failed == 0
        self._sweep_dates = set(self._by_date) if self._sweep_complete else set()
        self._write_through()
        self._swept = True
        if failed:
            log.warning(
                "kis_fallback_universe_symbol_failures",
                extra={"failed": failed, "requested_tickers": len(self._tickers)},
            )
        log.info(
            "kis_fallback_universe_sweep_complete",
            extra={
                "membership_as_of": self._membership_as_of,
                "requested_tickers": len(self._tickers),
                "usable_tickers": len(self._by_date.get(max(self._by_date, default=""), {})),
                "dates": len(self._by_date),
            },
        )

    def by_ticker(self, date: str, submarket: str) -> dict[str, OhlcvSnapshotRow]:
        if submarket != "KR":
            raise ValueError(f"KIS fallback supports only merged KR membership, got {submarket!r}")
        self._ensure_sweep()
        return dict(self._by_date.get(date, {}))

    def history(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        self._ensure_sweep()
        dated = self._bars_by_ticker.setdefault(ticker, {})
        while not dated or min(dated) > start:
            page_end = end if not dated else (
                datetime.strptime(min(dated), "%Y%m%d") - timedelta(days=1)
            ).strftime("%Y%m%d")
            if page_end < start:
                break
            page = self._query_stock(ticker, start, page_end)
            new_dates = {bar.date for bar in page} - set(dated)
            self._merge_bars(ticker, page)
            dated = self._bars_by_ticker[ticker]
            if not page or not new_dates:
                break
        self._rebuild_date_maps()
        self._write_through()
        return tuple(dated[d] for d in sorted(dated) if start <= d <= end)

    def calendar(self, start: str, end: str) -> list[str]:
        payload = self._client.query(
            tr_id=self._tr_index,
            path=_INDEX_PATH,
            params={
                "FID_COND_MRKT_DIV_CODE": "U",
                "FID_INPUT_ISCD": _KOSPI_ISCD,
                "FID_INPUT_DATE_1": start,
                "FID_INPUT_DATE_2": end,
                "FID_PERIOD_DIV_CODE": "D",
            },
        )
        fetched = parse_index_daily_bars(payload)
        cache = load_cache(self._index_cache_path)
        for bar in fetched:
            if bar.date < self._today:
                cache[bar.date] = [bar.open, bar.high, bar.low, bar.close]
        save_cache(self._index_cache_path, cache, idx_name="코스피")
        dates = {d for d, row in cache.items() if row is not None and start <= d <= end}
        dates.update(bar.date for bar in fetched if start <= bar.date <= end)
        return sorted(dates)


__all__ = ["KisKrxFallbackBackend"]
