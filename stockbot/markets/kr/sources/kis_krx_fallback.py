"""KR 완료 일봉 seam 의 **KIS 정규 구현**(DK-18 S8-a · 2026-09-03 KRX MDC 이탈).

owner 결정(2026-09-03): *"krx 완전히 빼고 … kis나 토스 api, creon api등등 다른데에서 대체"*.
KRX 계정이 CD007 로 잠겨 해제가 불가하므로 pykrx/MDC 는 라이브 스캔 경로에서 제거했고, 이
백엔드가 **폴백이 아니라 1차 소스**가 됐다(구 이름 ``KisKrxFallbackBackend``).

조달 축 3개:

* **멤버십**: ``kis_value_master.json``(KIS 마스터 zip 파생 · 무인증 정적 다운로드 · 일 갱신).
  구 구현은 ``data/state/market_ohlcv_history/KR_*.json`` 중 **최신 파일**을 멤버십으로 읽었는데,
  그 파일을 쓰는 write-through 가 all-or-nothing 이라 종목 실패 1건에 갱신이 영구히 막혀
  20260828 에 동결됐다(신규상장 누락·폐지 잔존이 coverage 1.0 · ``data_quality=OK`` 로 위장).
  멤버십 SSOT 를 마스터로 옮겨 그 순환을 끊었다. 2026-10-04(CLEAN-5)부터 그 per-date JSON 원장 자체가
  퇴역했다 — 스윕은 메모리의 date-map 만 채우고 파일에 쓰지 않는다(전시장 일봉 = lake KR D1).
* **일봉**: ``inquire-daily-itemchartprice``(종목당 1콜 스윕 + 과거 페이징).
* **거래일 캘린더**: ``inquire-daily-indexchartprice``(KOSPI ``0001``) + 로컬 지수 캐시.

**조정 기준 = 소비처별로 분리한다(DK-18 S8-e · quant-reviewer S1)**. 이 TR(``FHKST03010100``)의
``FID_ORG_ADJ_PRC`` 는 repo SSOT(:func:`trade.observe.feed.kis_daily_records.build_daily_chart_params`
— KIS 공식 open-trading-api 명세)가 **"0:수정주가 1:원주가"** 로 확정했다(일자별시세
``FHKST01010400`` 의 의미와 **반대**이니 혼동 금지).

* **전시장 스윕(``by_ticker``)**: ``"1"``(**원주가**) — 날짜별 스냅샷의 계약이 미수정(KRX 보드와 같은
  축)이기 때문이다. 구 구현은 여기서 ``"0"``(수정주가)을 받아 미수정 계약 파일에 계보 없이 써서, 한
  종목의 시계열이 writer 경계에서 조용히 기준을 갈아타게 만들었다.
* **per-symbol ``history()``**: ``"0"``(**수정주가**). ``KrxBarProvider.get_daily_history``·
  ``fetch_ohlcv_history`` 의 계약이 수정주가다(분할이 섞이면 252일 모멘텀·베타가 통째로 틀린다).

두 축은 **메모리에서도 분리 저장**한다(같은 dict 에 섞으면 분리한 의미가 없다).
"""
from __future__ import annotations

import math
from datetime import datetime, timedelta
from pathlib import Path

from stockbot.markets.kr.feed.kis_daily_records import parse_daily_bars
from stockbot.markets.kr.market_context.kis_index_records import parse_index_daily_bars
from stockbot.markets.kr.market_context.krx_index_history import load_cache, save_cache
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_DAILY_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"
_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"
_KOSPI_ISCD = "0001"
_HTS_AVLS_KRW_UNIT = 100_000_000.0  # KIS hts_avls: 억원

# FID_ORG_ADJ_PRC (FHKST03010100 전용 의미 — 모듈 docstring 의 SSOT 인용 참조).
_ADJ_ADJUSTED = "0"  # 수정주가 — per-symbol history 계약
_ADJ_RAW = "1"       # 원주가 — 날짜별 전시장 스냅샷 계약

# systemic breaker — 스윕을 조기 중단할 **실패 비율** 기준(quant-reviewer S2).
#
# 구 구현은 "연속 실패 N건"이었는데 멤버십이 코드 오름차순이라 **인접한 소수 종목 몇 개**(신규
# 상장 직후·정리매매·비정상 코드)가 나란히 실패하면 전체 스윕이 죽었다. 그러면 그 스캔은 봉이
# 없고, 러너가 재시도할 때마다 같은 자리에서 또 죽어 콜만 배로 든다. 판정을 "이 스윕이 통째로
# 무너지고 있나"(비율)로 바꾸고, 표본이 쌓이기 전에는 판정하지 않는다(min_attempts).
_SYSTEMIC_MIN_ATTEMPTS = 20
_SYSTEMIC_FAILURE_RATIO = 0.5


def _number(value: object) -> float | None:
    try:
        parsed = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return parsed if math.isfinite(parsed) else None


class KisDailyBarBackend:
    """KrxBarProvider의 세 seam(by_ticker·history·calendar)을 KIS 로 구현한다.

    최초 ``by_ticker`` 요청에서 멤버십 전체를 **원주가**로 종목당 한 번 조회하고, 응답의 모든
    날짜를 메모리의 date-map 으로 전치한다. 이후 날짜별 요청은 네트워크를 다시 호출하지 않는다.
    ``history`` 는 **수정주가**의 독립 축이라 스윕을 유발하지도, 스윕 결과를 재사용하지도 않는다.
    """

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        index_cache_path: str | Path,
        membership_path: str | Path,
        today_yyyymmdd: str,
        sweep_lookback_days: int = 180,
        systemic_min_attempts: int = _SYSTEMIC_MIN_ATTEMPTS,
        systemic_failure_ratio: float = _SYSTEMIC_FAILURE_RATIO,
    ) -> None:
        self._client = client
        self._index_cache_path = Path(index_cache_path)
        self._membership_path = Path(membership_path)
        self._today = today_yyyymmdd
        self._sweep_start = (
            datetime.strptime(today_yyyymmdd, "%Y%m%d") - timedelta(days=sweep_lookback_days)
        ).strftime("%Y%m%d")
        self._tr_daily = client.config.tr_ids.daily_chart
        self._tr_index = client.config.tr_ids.index_chart
        if systemic_min_attempts < 1:
            raise ValueError("systemic_min_attempts must be >= 1")
        if not 0.0 < systemic_failure_ratio <= 1.0:
            raise ValueError("systemic_failure_ratio must be in (0, 1]")
        self._systemic_min_attempts = systemic_min_attempts
        self._systemic_failure_ratio = systemic_failure_ratio
        self._membership_as_of, self._tickers = self._load_membership()
        # 원주가 축(스윕 → per-date 캐시)과 수정주가 축(history)은 절대 섞지 않는다.
        self._bars_by_ticker: dict[str, dict[str, DailyBar]] = {}
        self._adjusted_by_ticker: dict[str, dict[str, DailyBar]] = {}
        self._market_caps: dict[str, float] = {}
        self._by_date: dict[str, dict[str, OhlcvSnapshotRow]] = {}
        self._swept = False
        self._sweep_complete = False
        self._sweep_coverage = 0.0
        self._failed_tickers: tuple[str, ...] = ()
        # 이 프로세스에서 스윕이 한 번 무너졌다는 사실(재시도 억제 — quant-reviewer S2).
        self._sweep_error: str | None = None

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
            "sweep_error": self._sweep_error,
        }

    def _load_membership(self) -> tuple[str, tuple[str, ...]]:
        """멤버십 = KIS 밸류 마스터(``kis_value_master.json``). 부재/손상 → fail-loud.

        구 구현(일봉 캐시 최신 파일 glob)은 캐시 갱신이 막히면 멤버십도 같이 얼어붙는
        자기참조 구조였다. 마스터는 무인증 정적 zip 파생이라 KIS 인증·KRX 로그인과 무관하게
        매일 갱신되고, 빈/손상 스냅샷은 ``load_value_master_cache`` 가 None 으로 돌려준다
        (빈 유니버스로 위장하지 않는다).

        ⚠️ **모집단 규칙(문서화 · quant-reviewer S2)**: 여기서 남기는 것은 **6자리 숫자 코드**뿐
        이다(``len(c) == 6 and c.isdigit()``). KIS 일봉 TR 이 국내 주식 단축코드만 받기 때문인데,
        그 결과 이 스윕의 모집단은 KRX Open API 전시장 스냅샷보다 **좁다**(실측: Open API 에만 있는
        REIT 46 · 비숫자 코드 79). 전시장 일봉의 정본은 이 스윕이 아니라 lake KR D1(KRX 보드 전체)이다.
        """
        from stockbot.markets.kr.sources.kis_sector_master import load_value_master_cache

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

    def _query_stock(
        self, ticker: str, start: str, end: str, *, adjusted: bool
    ) -> list[DailyBar]:
        """종목 1건의 [start,end] 일봉 1콜(스윕이면 ``hts_avls`` 시총도 함께 기록).

        ``adjusted`` = 수정주가(``FID_ORG_ADJ_PRC="0"``) / 원주가(``"1"``) 선택. 의미의 SSOT 는
        ``kis_daily_records.build_daily_chart_params`` 이며, 어느 축으로 부를지는 **소비처의 계약**
        이 정한다(모듈 docstring). 시총은 스윕(원주가) 호출에서만 기록한다 — history 호출이 캡을
        먼저 채워 두면 스윕의 "캡 결손 = 실패" 판정이 그 종목에서 무력해진다.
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
                "FID_ORG_ADJ_PRC": _ADJ_ADJUSTED if adjusted else _ADJ_RAW,
            },
        )
        if not adjusted:
            output1 = payload.get("output1")
            if isinstance(output1, dict):
                avls = _number(output1.get("hts_avls"))
                if avls is not None and avls > 0:
                    self._market_caps[ticker] = avls * _HTS_AVLS_KRW_UNIT
        return parse_daily_bars(payload)

    def _merge_bars(
        self, store: dict[str, dict[str, DailyBar]], ticker: str, bars: list[DailyBar]
    ) -> None:
        dest = store.setdefault(ticker, {})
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

    def _ensure_sweep(self) -> None:
        """멤버십 전종목 1회 스윕(원주가). 같은 프로세스에서 한 번 무너지면 재시도하지 않는다.

        재시도 억제 이유(quant-reviewer S2): 이 스윕은 ``probe_latest_snapshot`` → ``_with_retry``
        (3회) → 러너 재시도(3회)의 안쪽에 있어, 실패가 최대 9회로 증폭돼 2,716콜 x 9 를 태운다.
        스윕이 무너지는 원인(인증·전면 장애)은 초 단위로 회복되지 않으므로 같은 프로세스 안에서는
        **첫 실패 사유를 그대로 다시 올린다**(사유 소실 없이 fail-loud).
        """
        if self._sweep_error is not None:
            raise RuntimeError(
                f"KIS daily sweep already failed in this process: {self._sweep_error} "
                "(retry suppressed — 같은 프로세스에서 재스윕하지 않는다)"
            )
        if self._swept:
            return
        try:
            self._run_sweep()
        except Exception as exc:
            self._sweep_error = str(exc)
            raise

    def _run_sweep(self) -> None:
        failed_tickers: list[str] = []
        attempted = 0
        for ticker in self._tickers:
            attempted += 1
            try:
                page = self._query_stock(
                    ticker, self._sweep_start, self._today, adjusted=False
                )
            except Exception:
                failed_tickers.append(ticker)
                self._check_systemic(attempted, len(failed_tickers), "symbol queries failed")
                continue
            if not page or ticker not in self._market_caps:
                failed_tickers.append(ticker)
                self._check_systemic(attempted, len(failed_tickers), "symbol queries unusable")
                continue
            self._merge_bars(self._bars_by_ticker, ticker, page)
        self._rebuild_date_maps()
        failed = len(failed_tickers)
        requested = len(self._tickers)
        self._failed_tickers = tuple(failed_tickers)
        self._sweep_complete = failed == 0
        self._sweep_coverage = (requested - failed) / requested if requested else 0.0
        self._swept = True
        if failed:
            log.warning(
                "kis_daily_sweep_symbol_failures",
                extra={
                    "failed": failed,
                    "requested_tickers": requested,
                    "coverage": round(self._sweep_coverage, 6),
                    "failed_sample": failed_tickers[:10],
                },
            )
        log.info("kis_daily_sweep_complete", extra=self.sweep_evidence())

    def _check_systemic(self, attempted: int, failed: int, what: str) -> None:
        """실패 **비율**로 전면 장애를 판정한다(인접 소수 종목 실패로 오판하지 않는다)."""
        if attempted < self._systemic_min_attempts:
            return
        if failed / attempted < self._systemic_failure_ratio:
            return
        raise RuntimeError(
            f"KIS daily sweep systemic failure: {what} "
            f"({failed}/{attempted} = {failed / attempted:.0%} >= "
            f"{self._systemic_failure_ratio:.0%})"
        )

    def by_ticker(self, date: str, submarket: str) -> dict[str, OhlcvSnapshotRow]:
        if submarket != "KR":
            raise ValueError(
                f"KIS daily backend supports only merged KR membership, got {submarket!r}"
            )
        self._ensure_sweep()
        return dict(self._by_date.get(date, {}))

    def history(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        """1종목 [start,end] **수정주가** 일봉(오래된→최신) — 종목별 페이징 + 메모리 캐시.

        스윕과 무관한 독립 축이다(S8-e): 스윕을 유발하지 않고, 스윕이 받아 둔 원주가 봉을
        재사용하지도 않으며, date-map 재구축·per-date write-through 도 하지 않는다. 구 구현은 이
        셋을 매 호출마다 했고(실측 2.23s/호출 · 종목 300 = 669s · 파일락 수만 회), **원주가 캐시에
        수정주가를 써 넣는** S1 결함의 두 번째 경로이기도 했다.
        """
        dated = self._adjusted_by_ticker.setdefault(ticker, {})
        while not dated or min(dated) > start:
            page_end = end if not dated else (
                datetime.strptime(min(dated), "%Y%m%d") - timedelta(days=1)
            ).strftime("%Y%m%d")
            if page_end < start:
                break
            page = self._query_stock(ticker, start, page_end, adjusted=True)
            new_dates = {bar.date for bar in page} - set(dated)
            self._merge_bars(self._adjusted_by_ticker, ticker, page)
            dated = self._adjusted_by_ticker[ticker]
            if not page or not new_dates:
                break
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
