"""KR 완료 일봉 seam 의 **KIS 정규 구현**(DK-18 S8-a · 2026-09-03 KRX MDC 이탈).

owner 결정(2026-09-03): *"krx 완전히 빼고 … kis나 토스 api, creon api등등 다른데에서 대체"*.
KRX 계정이 CD007 로 잠겨 해제가 불가하므로 pykrx/MDC 는 라이브 스캔 경로에서 제거했고, 이
백엔드가 **폴백이 아니라 1차 소스**가 됐다(구 이름 ``KisKrxFallbackBackend``).

조달 축 3개:

* **멤버십**: ``kis_value_master.json``(KIS 마스터 zip 파생 · 무인증 정적 다운로드 · 일 갱신).
  구 구현은 ``data/state/market_ohlcv_history/KR_*.json`` 중 **최신 파일**을 멤버십으로 읽었는데,
  그 파일을 쓰는 write-through 가 all-or-nothing 이라 종목 실패 1건에 갱신이 영구히 막혀
  20260828 에 동결됐다(신규상장 누락·폐지 잔존이 coverage 1.0 · ``data_quality=OK`` 로 위장).
  멤버십 SSOT 를 마스터로 옮겨 그 순환을 끊고, write-through 는 아래처럼 부분 허용으로 바꿨다.
* **일봉**: ``inquire-daily-itemchartprice``(종목당 1콜 스윕 + 과거 페이징).
* **거래일 캘린더**: ``inquire-daily-indexchartprice``(KOSPI ``0001``) + 로컬 지수 캐시.

⚠️ **조정 기준 미확인**: 일봉은 ``FID_ORG_ADJ_PRC="0"`` 으로 조회한다. 이 값이 pykrx
``adjusted=True``(수정주가)와 같은 시계열을 주는지는 **대조 기록이 없다** — 미확인으로 남긴다
(추정 금지). 액면분할·유상증자로 생기는 시계열 불연속은 하류의
``krx_ohlcv_cache._has_corporate_action_gap``(±31% 초과 갭 → series omit)이 막는다.
"""
from __future__ import annotations

import math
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
_HTS_AVLS_KRW_UNIT = 100_000_000.0  # KIS hts_avls: 억원

# write-through 최소 커버리지 = (성공 종목 수 / 멤버십 종목 수). 구 구현은 ``failed == 0`` 만
# 허용해 2,716종목 중 매일 나오는 실패 2건이 **캐시 갱신 자체를 영구 차단**했다(멤버십 동결의
# 근본원인). 부분 허용으로 바꾸되 하한을 둔다 — 스윕이 통째로 무너진 날의 degenerate 스냅샷을
# 완료 세션으로 영속하면 그 날짜 파일은 absent-check 때문에 다시 고쳐지지 않는다.
_WRITE_THROUGH_MIN_COVERAGE = 0.95


def _number(value: object) -> float | None:
    try:
        parsed = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return parsed if math.isfinite(parsed) else None


class KisDailyBarBackend:
    """KrxBarProvider의 세 seam(by_ticker·history·calendar)을 KIS 로 구현한다.

    최초 ``by_ticker`` 요청에서 멤버십 전체를 종목당 한 번 조회하고, 응답의 모든 날짜를 메모리의
    date-map 으로 전치한다. 이후 날짜별 요청은 네트워크를 다시 호출하지 않는다.
    """

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        cache_dir: str | Path,
        index_cache_path: str | Path,
        membership_path: str | Path,
        today_yyyymmdd: str,
        sweep_lookback_days: int = 180,
        max_consecutive_failures: int = 5,
        min_write_coverage: float = _WRITE_THROUGH_MIN_COVERAGE,
    ) -> None:
        self._client = client
        self._cache_dir = Path(cache_dir)
        self._index_cache_path = Path(index_cache_path)
        self._membership_path = Path(membership_path)
        self._min_write_coverage = min_write_coverage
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
        self._sweep_coverage = 0.0
        self._failed_tickers: tuple[str, ...] = ()
        self._written_dates: tuple[str, ...] = ()
        self._sweep_dates: set[str] = set()
        self._disk_cache = MarketOhlcvCache(self._cache_dir, ("KR",), prefix="KR")

    @property
    def membership_as_of(self) -> str:
        """멤버십 스냅샷의 as-of(YYYYMMDD) — 값과 신선도는 항상 함께 나간다."""
        return self._membership_as_of

    @property
    def membership_size(self) -> int:
        return len(self._tickers)

    @property
    def sweep_complete(self) -> bool:
        """전체 membership 종목이 결손 없이 수집됐는지 반환한다."""
        self._ensure_sweep()
        return self._sweep_complete

    def sweep_evidence(self) -> dict[str, object]:
        """스윕 실측 증거 — 조립·표면이 그대로 실어 나른다(조용한 결손 금지).

        ``by_ticker`` 이전에 부르면 아직 스윕 전이므로 ``swept=False`` 로 정직하게 나간다
        (스윕을 유발하지 않는다 — 조립 시점 로그가 2,716콜을 촉발하면 안 된다).
        """
        return {
            "membership_source": "kis_value_master",
            "membership_as_of": self._membership_as_of,
            "membership_size": len(self._tickers),
            "swept": self._swept,
            "sweep_complete": self._sweep_complete,
            "sweep_coverage": round(self._sweep_coverage, 6),
            "failed_tickers": len(self._failed_tickers),
            "failed_sample": list(self._failed_tickers[:10]),
            "write_through_dates": len(self._written_dates),
        }

    def _load_membership(self) -> tuple[str, tuple[str, ...]]:
        """멤버십 = KIS 밸류 마스터(``kis_value_master.json``). 부재/손상 → fail-loud.

        구 구현(일봉 캐시 최신 파일 glob)은 캐시 갱신이 막히면 멤버십도 같이 얼어붙는
        자기참조 구조였다. 마스터는 무인증 정적 zip 파생이라 KIS 인증·KRX 로그인과 무관하게
        매일 갱신되고, 빈/손상 스냅샷은 ``load_value_master_cache`` 가 None 으로 돌려준다
        (빈 유니버스로 위장하지 않는다).
        """
        from trade.observe.providers.kis_sector_master import load_value_master_cache

        snapshot = load_value_master_cache(self._membership_path)
        if snapshot is None:
            raise RuntimeError(
                f"KIS value-master membership unavailable or unusable: {self._membership_path}"
            )
        tickers = tuple(
            sorted(c for c in snapshot.rows if len(c) == 6 and c.isdigit())
        )
        if not tickers:
            raise RuntimeError(
                f"KIS value-master membership has no 6-digit KR tickers: {self._membership_path}"
            )
        return snapshot.asof, tickers

    def _query_stock(self, ticker: str, start: str, end: str) -> list[DailyBar]:
        """종목 1건의 [start,end] 일봉 + ``hts_avls``(시총·억원) 1콜.

        ⚠️ ``FID_ORG_ADJ_PRC="0"`` = KIS 의 수정주가/원주가 선택 플래그. **이 값이 pykrx
        ``adjusted=True`` 수정주가와 동일한 시계열을 주는지는 대조하지 않았다(미확인)** —
        구 KRX 경로와 byte 동일하다고 주장하지 않는다. 분할·증자 불연속의 하류 방어는
        ``krx_ohlcv_cache._has_corporate_action_gap``(±31% 초과 갭 → series omit)이다.
        """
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
        """수집한 완료 세션을 per-date 캐시에 반영한다(성공분 기록 · 실패는 evidence 로).

        구 구현은 ``sweep_complete``(=실패 0)일 때만 썼다. 2,716종목 스윕에서 실패 0 은 사실상
        일어나지 않으므로 캐시가 20260828 에 멈췄고, 멤버십을 그 캐시에서 읽던 구조 때문에
        유니버스까지 함께 동결됐다. 이제는 **커버리지 하한**(:data:`_WRITE_THROUGH_MIN_COVERAGE`)
        만 넘으면 성공분을 쓴다. 하한 미달(스윕 붕괴)은 쓰지 않는다 — 날짜 파일은 absent-check
        때문에 한 번 쓰이면 다시 고쳐지지 않아서, degenerate 스냅샷은 영구 오염이 된다.

        오늘(``self._today``)은 진행 중 봉일 수 있어 계속 제외한다(완료봉 계약).
        """
        written = set(self._written_dates)
        for date in sorted(self._sweep_dates):
            if date >= self._today:
                continue
            rows = self._by_date.get(date, {})
            if not rows:
                continue
            if self._disk_cache.store_snapshots(date, rows):
                written.add(date)
        self._written_dates = tuple(sorted(written))

    def _ensure_sweep(self) -> None:
        if self._swept:
            return
        failed_tickers: list[str] = []
        consecutive_failed = 0
        for ticker in self._tickers:
            try:
                page = self._query_stock(ticker, self._sweep_start, self._today)
            except Exception:
                failed_tickers.append(ticker)
                consecutive_failed += 1
                if consecutive_failed >= self._max_consecutive_failures:
                    raise RuntimeError(
                        "KIS daily sweep systemic failure: consecutive symbol queries failed"
                    ) from None
                continue
            if not page or ticker not in self._market_caps:
                failed_tickers.append(ticker)
                consecutive_failed += 1
                if consecutive_failed >= self._max_consecutive_failures:
                    raise RuntimeError(
                        "KIS daily sweep systemic failure: consecutive symbol queries unusable"
                    ) from None
                continue
            consecutive_failed = 0
            self._merge_bars(ticker, page)
        self._rebuild_date_maps()
        failed = len(failed_tickers)
        requested = len(self._tickers)
        self._failed_tickers = tuple(failed_tickers)
        self._sweep_complete = failed == 0
        self._sweep_coverage = (requested - failed) / requested if requested else 0.0
        write_ok = self._sweep_coverage >= self._min_write_coverage
        self._sweep_dates = set(self._by_date) if write_ok else set()
        self._write_through()
        self._swept = True
        if failed:
            log.warning(
                "kis_daily_sweep_symbol_failures",
                extra={
                    "failed": failed,
                    "requested_tickers": requested,
                    "coverage": round(self._sweep_coverage, 6),
                    "write_through": write_ok,
                    "failed_sample": failed_tickers[:10],
                    "reason": None if write_ok else "SWEEP_COVERAGE_BELOW_FLOOR",
                },
            )
        log.info("kis_daily_sweep_complete", extra=self.sweep_evidence())

    def by_ticker(self, date: str, submarket: str) -> dict[str, OhlcvSnapshotRow]:
        if submarket != "KR":
            raise ValueError(
                f"KIS daily backend supports only merged KR membership, got {submarket!r}"
            )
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


__all__ = ["KisDailyBarBackend"]
