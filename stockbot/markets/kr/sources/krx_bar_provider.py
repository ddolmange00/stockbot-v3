"""KrxBarProvider — KR 일봉 universe-bar + 일봉 history provider (A-1).

`BarProvider`(get_universe_bars) + `DailyHistoryProvider`(get_daily_history) 둘 다 구현.
**소스는 주입점(by_ticker_fn/history_fn/calendar_fn)이 정한다** — 라이브는 KIS 일봉 백엔드
(``build_kis_daily_provider``), 오프라인 측정은 로컬 봉 아카이브(``ArchiveBarSource``)다.
구 KRX MDC(pykrx) 배선은 DK-18 S8 에서 전부 제거했다.

핵심 안전 규율(라이브 probe로 확정한 함정 대응):
- **비거래일 함정**: 캘린더 날짜로 직접 스냅샷을 부르지 않는다. 거래일을 캘린더(기본 = XKRX
  로컬 세션 테이블)로 먼저 확정한 뒤 그 날짜에만 호출한다 — 무거래일 스냅샷은 소스에 따라
  빈 프레임이 아니라 close=0 행으로 오기 때문이다.
- **오늘 partial 봉**: 장중에는 오늘 봉이 포함된다 → 완료봉 지표는 오늘(today_yyyymmdd) 제외.
- **RVOL 분모**: 최신 완료일 volume / 그 이전 20일 평균(최신 제외) — 이벤트 거래량이 분모를
  희석하지 않게(Codex 검수 반영).
- **부족 이력 정직 제외**: 완료봉 < min_history_bars(또는 결손)인 종목은 BarData를 만들지
  못하므로 universe에서 제외(float 필드에 NaN/0 날조 금지). 신규상장·장기정지 종목.
- adjusted: history 는 수정주가(패턴 정확), universe 윈도우 bulk 는 원주가 스냅샷(split 드뭄 —
  coarse 필터/scout용, 경계 문서화).
"""
from __future__ import annotations

import time as _time
from collections.abc import Callable
from datetime import datetime, timedelta

from stockbot.market_data.bar_integrity import daily_series_integrity
from stockbot.market_data.indicators.daily_indicators import avg_volume, wilder_atr
from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none
from stockbot.markets.kr.calendar.market_session import latest_completed_session
from stockbot.markets.kr.sources.krx_ohlcv import (
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_history,
)
from stockbot.shared.contracts.bar_integrity import PRICE_BASIS_RAW, BarIntegrity
from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now

log = get_logger(__name__)

# candidate-schema market → 서브마켓. KR = KOSPI + KOSDAQ (전체 국장 universe).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# 최신 완료 세션 bulk가 이 수 미만의 유효종목만 내면 = 잘못된 거래일/대량 fetch 실패로 간주,
# degenerate universe를 조용히 내보내지 않고 fail-loud. KOSPI+KOSDAQ 정상 세션은 수천 종목.
_MIN_LATEST_SESSION_TICKERS = 500
_UNSET = object()  # sentinel: cutoff cache unset (None is a valid "no completed session" value)


class KrxProviderError(RuntimeError):
    """라이브 KRX universe 빌드 실패(잘못된 거래일/fetch 실패 → degenerate universe 방지)."""


def _kr_submarkets(market: str) -> tuple[str, ...]:
    subs = _MARKET_MAP.get(market)
    if subs is None:
        raise ValueError(f"KrxBarProvider: 지원하지 않는 market {market!r} (지원: {sorted(_MARKET_MAP)})")
    return subs


def _dash(yyyymmdd: str) -> str:
    return f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:8]}"


def _default_calendar_fn(start: str, end: str) -> list[str]:
    """거래일 캘린더 기본값 = **XKRX 로컬 세션 테이블**(네트워크·로그인 0, DK-18 S8 최종 purge).

    구 구현은 pykrx 로 KOSPI 지수(1001) 산출일을 받아 왔다(= MDC 스크래핑). owner 결정으로 KRX
    를 완전히 뺐으므로 기본값은 ``exchange_calendars`` XKRX 다 — 개별종목 정지와 무관한 시장
    개장일이라는 성질은 지수 캘린더와 같고, 음력 공휴일까지 패키지 내장 데이터로 판정한다.

    라이브 스캔은 이 기본값에 의존하지 않는다: ``build_kis_daily_provider`` 가 KIS 지수 일봉
    (``KisDailyBarBackend.calendar``)을 ``calendar_fn`` 으로 주입한다. 이 기본값이 실제로 쓰이는
    곳은 provider 를 갖지 않는 조립 경로(``build_sector_rs_lookup_for_session``)와 캘린더를 안
    주입한 테스트다.

    XKRX 를 못 얻으면 **요일 폴백으로 내려가지 않는다** — 공휴일을 거래일로 세면 최신 완료 세션
    anchor 가 하루 밀려 미완료·부재 세션을 완료로 오판한다(look-ahead). 소스가 없으면 없다고
    말한다(``KrxProviderError``).
    """
    calendar = xkrx_calendar_or_none()
    if calendar is None:
        raise KrxProviderError(
            "KR trading-day calendar unavailable: exchange_calendars XKRX could not be loaded "
            "(pykrx/KRX MDC index calendar was removed in DK-18 S8)"
        )
    try:
        cursor = datetime.strptime(start, "%Y%m%d").date()
        last = datetime.strptime(end, "%Y%m%d").date()
    except (TypeError, ValueError) as exc:
        raise KrxProviderError(f"invalid calendar range {start!r}..{end!r}") from exc
    dates: list[str] = []
    while cursor <= last:
        yyyymmdd = cursor.strftime("%Y%m%d")
        if calendar.is_open_day(yyyymmdd):
            dates.append(yyyymmdd)
        cursor += timedelta(days=1)
    return dates


class KrxBarProvider:
    """KR 일봉 provider. 소스는 주입된 seam(KIS 백엔드 / 로컬 아카이브)이 결정한다."""

    name = "krx"
    # SCAN-2 capability advertisement: 완료 일봉 universe + 종목별 일봉 history만 제공.
    # 분봉(minute_bars)은 미제공 → INTRADAY_HOT은 KIS 분봉 provider와 합집합으로만 통과(SCAN-6).
    # NXT profile은 runnable=False(signal funnel 미배선)로 게이트(scan_profile.py).
    capabilities = frozenset({"daily_bars", "daily_history"})

    def __init__(
        self,
        market: str = "KR",
        *,
        today_yyyymmdd: str | None = None,
        universe_window: int = 25,
        min_history_bars: int = 21,
        calendar_lookback_days: int = 60,
        history_lookback_days: int = 420,
        min_latest_session_tickers: int = _MIN_LATEST_SESSION_TICKERS,
        throttle_sec: float = 0.2,
        max_retries: int = 2,
        retry_backoff_sec: float = 0.5,
        sleep_fn: Callable[[float], None] | None = None,
        submarkets: tuple[str, ...] | None = None,
        source_name: str | None = None,
        by_ticker_fn: Callable[[str, str], dict[str, OhlcvSnapshotRow]] | None = None,
        history_fn: Callable[[str, str, str], tuple[DailyBar, ...]] | None = None,
        calendar_fn: Callable[[str, str], list[str]] | None = None,
        now_fn: Callable[[], datetime] | None = None,
    ) -> None:
        self._submarkets = tuple(submarkets) if submarkets is not None else _kr_submarkets(market)
        if not self._submarkets:
            raise ValueError("KrxBarProvider: submarkets must be non-empty")
        if source_name is not None:
            self.name = source_name
        self._today = today_yyyymmdd or market_trading_date(market).replace("-", "")
        # now_fn (tz-aware) decides whether TODAY's session is complete (>= 15:30 KST) so a
        # post-close scan includes today's final bar. Default utc_now. (SCAN-3)
        self._now_fn = now_fn if now_fn is not None else utc_now
        self._universe_window = universe_window
        self._min_history_bars = min_history_bars
        self._calendar_lookback = calendar_lookback_days
        self._history_lookback = history_lookback_days
        self._min_latest_tickers = min_latest_session_tickers
        self._throttle = throttle_sec
        self._max_retries = max_retries
        self._retry_backoff = retry_backoff_sec
        self._sleep = sleep_fn if sleep_fn is not None else _time.sleep
        # fetch_ohlcv_history는 (start,end,ticker) → tuple[DailyBar]; by_ticker는 (date,market)→dict
        self._by_ticker = by_ticker_fn if by_ticker_fn is not None else fetch_ohlcv_by_ticker
        self._history = history_fn if history_fn is not None else fetch_ohlcv_history
        self._calendar_fn = calendar_fn if calendar_fn is not None else _default_calendar_fn
        self._snapshot_cache: dict[tuple[str, str], dict[str, OhlcvSnapshotRow]] = {}
        self._sessions_cache: list[str] | None = None
        self._cutoff_cache: object = _UNSET   # str (YYYYMMDD) | None, once computed
        self._cal_cache: list[str] | None = None

    # ---- transient 재시도 -------------------------------------------------- #

    def _with_retry(self, what: str, fn: Callable[[], object]) -> object:
        """bounded 재시도+백오프. 마지막 시도까지 실패하면 예외 전파(호출자가 처리)."""
        last: Exception | None = None
        for attempt in range(self._max_retries + 1):
            try:
                return fn()
            except Exception as exc:
                last = exc
                if attempt < self._max_retries:
                    log.warning("krx_fetch_retry", extra={"what": what, "attempt": attempt + 1})
                    self._sleep(self._retry_backoff * (attempt + 1))
        assert last is not None
        raise last

    # ---- 거래일 캘린더 ------------------------------------------------------ #

    def _cutoff(self) -> str | None:
        """최신 완료 거래일 YYYYMMDD, 또는 None(완료 세션 없음). cal+now 캐시.

        SCAN-3: `d < today`(오늘 무조건 제외)를 폐기하고 SessionCalendar의
        latest_completed_session으로 대체 — KRX 마감(15:30 KST) 후 오늘이 거래일이면 오늘
        완료봉을 포함, 그 전이면 직전 거래일까지. 장마감 후 스캔이 어제 데이터를 보던 버그
        (대표님 "오늘 장마감 종목") 근본수정. 거래일 집합 = KOSPI 지수 캘린더(주말/공휴일 자동
        제외). ⚠️ by_ticker가 15:30 후 오늘 완료봉을 실제로 주는지는 라이브 probe로 확인(SCAN-5/
        다음 거래일) — cutoff는 15:30 후에만 오늘을 포함하므로 partial 오염은 구조적으로 차단.
        """
        if self._cutoff_cache is not _UNSET:
            return self._cutoff_cache  # type: ignore[return-value]
        start = (datetime.strptime(self._today, "%Y%m%d") - timedelta(days=self._calendar_lookback)).strftime("%Y%m%d")
        cal = self._with_retry("calendar", lambda: self._calendar_fn(start, self._today))
        # Keep only well-formed YYYYMMDD in _cal_cache (Codex MINOR): _completed_sessions filters
        # _cal_cache by `d <= cutoff` as strings, so a malformed entry must not survive there.
        dates = []
        valid: list[str] = []
        for d in cal:
            try:
                dates.append(datetime.strptime(d, "%Y%m%d").date())
            except (ValueError, TypeError):
                continue
            valid.append(d)
        self._cal_cache = valid
        cutoff_date = latest_completed_session(self._now_fn(), dates)
        self._cutoff_cache = cutoff_date.strftime("%Y%m%d") if cutoff_date is not None else None
        return self._cutoff_cache  # type: ignore[return-value]

    def _completed_sessions(self) -> list[str]:
        """최신 완료 거래일들(오름차순, 최대 universe_window개). 완료 기준=_cutoff(15:30 후 오늘 포함).

        거래일 = KOSPI 지수 산출일(주말/공휴일 자동 제외·개별종목 정지 무관, Codex A-1-6).
        by_ticker를 캘린더 날짜로 직접 부르면 0봉 함정에 빠지므로 금지(지수 캘린더가 준 거래일에만 호출).
        """
        if self._sessions_cache is not None:
            return self._sessions_cache
        cutoff = self._cutoff()
        if cutoff is None or self._cal_cache is None:
            self._sessions_cache = []
            return self._sessions_cache
        sessions = [d for d in self._cal_cache if d <= cutoff]
        sessions = sessions[-self._universe_window:]
        self._sessions_cache = sessions
        return sessions

    @property
    def latest_completed_date(self) -> str | None:
        """최신 완료 세션(YYYY-MM-DD) — run_scan expected_bar_date로 주입(주말 STALE 방지)."""
        sessions = self._completed_sessions()
        return _dash(sessions[-1]) if sessions else None

    def _snapshot(self, date: str, submarket: str) -> dict[str, OhlcvSnapshotRow]:
        key = (date, submarket)
        cached = self._snapshot_cache.get(key)
        if cached is None:
            cached = self._with_retry(
                f"by_ticker:{submarket}:{date}",
                lambda: self._by_ticker(date, submarket),
            )
            self._snapshot_cache[key] = cached
        return cached

    def _validate_latest_counts(
        self, latest_session: str, latest_valid_per_sub: dict[str, int]
    ) -> None:
        per_sub_floor = self._min_latest_tickers // len(self._submarkets)
        for sub in self._submarkets:
            valid_sub = latest_valid_per_sub.get(sub, 0)
            if valid_sub < per_sub_floor:
                raise KrxProviderError(
                    f"최신 완료세션 {latest_session} 서브마켓 {sub} 유효종목 {valid_sub} < "
                    f"{per_sub_floor} — 잘못된 거래일 또는 서브마켓 fetch 실패"
                    "(부분시장 결손 degenerate universe 방지)"
                )

    def probe_latest_snapshot(self) -> None:
        """조립 시 최신 완료일 bulk endpoint를 1회 검증하고 본 스캔용으로 캐시한다."""
        sessions = self._completed_sessions()
        if not sessions:
            return
        latest = sessions[-1]
        counts = {
            sub: sum(1 for row in self._snapshot(latest, sub).values() if _finite_positive_ohlc(row))
            for sub in self._submarkets
        }
        self._validate_latest_counts(latest, counts)

    # ---- universe bars ----------------------------------------------------- #

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        sessions = self._completed_sessions()
        if len(sessions) < self._min_history_bars:
            log.warning("krx_provider_insufficient_sessions", extra={"sessions": len(sessions)})
            return {}
        latest_dash = _dash(sessions[-1])

        latest_session = sessions[-1]

        # 거래일별 전종목 스냅샷(서브마켓 병합). 0봉 함정 방지 위해 거래일에만 호출. 재시도 래핑.
        per_date: dict[str, dict[str, OhlcvSnapshotRow]] = {}
        latest_valid_per_sub: dict[str, int] = {}
        # 소속 보드(KOSPI|KOSDAQ) 사실값 — 페치 서브마켓이 곧 종목의 보드. 최신 세션의 페치에서만 채운다
        # (universe = 최신 세션 상장 종목이 SSOT; 종목의 보드는 세션 간 불변). 상장이전 이력엔 없는 종목도
        # 최신 세션에 있으면 보드가 스탬프된다. 보드 라우팅(안 B)의 사실값 원천 — 추정 아님.
        ticker_board: dict[str, str] = {}
        for date in sessions:
            merged: dict[str, OhlcvSnapshotRow] = {}
            for sub in self._submarkets:
                sub_rows = self._snapshot(date, sub)
                if date == latest_session:
                    latest_valid_per_sub[sub] = sum(
                        1 for r in sub_rows.values() if _finite_positive_ohlc(r)
                    )
                    if sub in {"KOSPI", "KOSDAQ"}:
                        for t in sub_rows:
                            ticker_board[t] = sub  # 페치 서브마켓 = 종목 보드(사실값)
                merged.update(sub_rows)
                self._sleep(self._throttle)
            per_date[date] = merged

        # floor 가드(MAJOR-2 + F 등록부 항목 '1'): 최신 세션의 유효 종목이 비정상적으로 적으면 =
        # 잘못된 거래일/대량 fetch 실패 → degenerate universe를 조용히 내보내지 않고 fail-loud. 병합-후
        # 총합만 검사하면 한 서브마켓(예: KOSDAQ) 전면 outage 시 다른 서브마켓(KOSPI) 단독으로 총합
        # floor를 넘겨 KR-wide universe로 둔갑할 수 있다 → **서브마켓별로** floor를 검사한다. per-submarket
        # floor = 총 floor를 서브마켓 수로 균등 분배(_MIN_LATEST_SESSION_TICKERS // n): 정상 세션(KOSPI/
        # KOSDAQ 각각 수백~수천)은 통과하고 한 서브마켓 결손(≈0)은 트립. 균등분배는 서브마켓별 상장수를
        # 날조하지 않는 보수적 하한(원칙 A — per-market listing count를 추정하지 않는다).
        self._validate_latest_counts(latest_session, latest_valid_per_sub)
        latest_rows = per_date[latest_session]

        # 최신 세션에 '유효한' row가 있는 종목만 후보(MAJOR-1: 최신 결손 종목을 옛 봉으로 위장 금지).
        bars: dict[str, BarData] = {}
        excluded = 0
        for ticker, latest_row in latest_rows.items():
            if not _finite_positive_ohlc(latest_row):
                excluded += 1
                continue
            series, integrity = self._aligned_series(ticker, sessions, per_date)
            bar = self._build_bar(
                ticker, series, latest_session, latest_dash,
                board=ticker_board.get(ticker),
                integrity=integrity,
            )
            if bar is None:
                excluded += 1
                continue
            bars[ticker] = bar
        log.info(
            "krx_universe_bars",
            extra={"sessions": len(sessions), "built": len(bars), "excluded_insufficient": excluded},
        )
        return bars

    def _aligned_series(
        self, ticker: str, sessions: list[str], per_date: dict[str, dict[str, OhlcvSnapshotRow]]
    ) -> tuple[list[tuple[str, OhlcvSnapshotRow]], BarIntegrity]:
        """종목의 완료봉 시계열(오름차순, date 동반) + **그 압축의 계량**.

        결손/0/비유한 OHLC 세션은 제외한다(날조 금지). 그런데 그렇게 제외하면 남은 봉들이 **연속인
        것처럼** 이어 붙는다 — ATR14·RVOL20 이 실제로는 비연속 창에서 계산되는데 그 사실이 어디에도
        남지 않았다(2026-09-05 실측: KR 2,498 종목 중 68 종목[2.72%]이 60 세션 창 내부에 결번을
        가졌는데 플래그 0). 여기서 세는 :class:`BarIntegrity` 가 그 압축의 영수증이고, 값 자체는
        바꾸지 않는다(관측 전용 — 차단 승격은 후속 T4).
        """
        out: list[tuple[str, OhlcvSnapshotRow]] = []
        for date in sessions:
            row = per_date.get(date, {}).get(ticker)
            if row is None or not _finite_positive_ohlc(row):
                continue
            out.append((date, row))
        integrity = daily_series_integrity(
            [date for date, _row in out],
            expected_sessions=sessions,
            latest_completed_session=sessions[-1] if sessions else None,
            # universe 윈도우 bulk 는 **원주가** 스냅샷이다(모듈 docstring 'adjusted' 절 ·
            # krx_ohlcv_cache._has_corporate_action_gap 이 같은 사실 위에 서 있다).
            price_basis=PRICE_BASIS_RAW,
        )
        return out, integrity

    def _build_bar(
        self, ticker: str, dated_series: list[tuple[str, OhlcvSnapshotRow]],
        latest_session: str, latest_dash: str,
        board: str | None = None,
        integrity: BarIntegrity | None = None,
    ) -> BarData | None:
        """완료봉 시계열 → BarData. 부족/지표 불가/최신세션 결손 → None(universe서 제외, 정직).

        ``board`` = 소속 보드(KOSPI|KOSDAQ) 사실값(페치 서브마켓 origin). 미상 → None(하위호환).
        ``integrity`` = :meth:`_aligned_series` 가 센 결번 계량(관측 전용, 값·필터 불변).
        """
        if len(dated_series) < self._min_history_bars:
            return None
        # MAJOR-1: 시계열의 최신 봉이 실제 latest_session이어야 함(옛 봉을 최신일로 위장 금지).
        if dated_series[-1][0] != latest_session:
            return None
        series = [r for _, r in dated_series]
        atr = wilder_atr(series, 14)
        avg_vol = avg_volume(series[:-1], 20)  # 최신 제외(RVOL 분모 = 이전 20일)
        if atr is None or atr <= 0 or avg_vol is None or avg_vol <= 0:
            return None
        latest = series[-1]
        prior = series[-2]
        rvol = latest.volume / avg_vol
        return BarData(
            symbol=ticker,
            trading_date=latest_dash,
            open=latest.open,
            high=latest.high,
            low=latest.low,
            close=latest.close,
            volume=int(latest.volume),
            market_cap_krw=latest.market_cap_krw,
            avg_volume_20=avg_vol,
            atr_14=atr,
            rvol=rvol,
            prior_high=prior.high,
            prior_low=prior.low,
            prior_close=prior.close,
            vwap=None,            # KRX 일봉엔 장중 VWAP 없음(intraday=KIS, A-2-5)
            premarket_high=None,
            premarket_low=None,
            turnover_krw=latest.turnover_krw,  # 공식 거래대금(R2: closexvolume 재계산 제거)
            board=board,  # 소속 보드(KOSPI|KOSDAQ) 사실값 — 안 B board별 레짐 라우팅 축
            bar_integrity=integrity,  # 결번 계량(관측 전용 — 지표·필터를 바꾸지 않는다)
        )

    # ---- daily history (A-0 specialist) ------------------------------------ #

    def get_daily_history(
        self, symbol: str, trading_date: str, *, lookback_days: int | None = None
    ) -> tuple[DailyBar, ...] | None:
        """완료 일봉 history(수정주가, 오늘 partial 제외). 비어있으면 None(NO_DAILY_HISTORY).

        per-symbol transient 실패는 재시도 후에도 실패 시 None(전체 scan 중단보다 안전 —
        그 종목만 NO_DAILY_HISTORY로 정직 처리, Codex MAJOR-4). 데이터 자체가 비어도 None.

        ``lookback_days``(DK-2): 차트 기록용 deep 재조회 override(캘린더일). None = funnel
        기본 ``history_lookback_days`` — 기본값을 올리면 스카우트/레벨 신호 입력이
        드리프트하므로(§G 측정 없는 파라미터 변경 금지) 표시용 심도는 이 override 로만 쓴다.
        per-symbol history 는 기간과 무관하게 seam 1콜이라 콜 수는 같다.
        """
        cutoff = self._cutoff()  # SCAN-3: 15:30 후 오늘 포함, 그 전 어제까지 (universe와 동일 기준)
        if cutoff is None:
            return None
        lookback = self._history_lookback if lookback_days is None else int(lookback_days)
        start = (datetime.strptime(self._today, "%Y%m%d") - timedelta(days=lookback)).strftime("%Y%m%d")
        try:
            bars = self._with_retry(f"history:{symbol}", lambda: self._history(start, self._today, symbol))
        except Exception:
            log.warning("krx_daily_history_failed", extra={"symbol": symbol})
            return None
        completed = tuple(b for b in bars if b.date <= cutoff)  # 완료 세션까지(오늘봉은 15:30 후만)
        return completed or None


def _finite_positive_ohlc(row: OhlcvSnapshotRow) -> bool:
    import math

    if not math.isfinite(row.market_cap_krw) or row.market_cap_krw <= 0:
        return False
    return daily_bar_issue_values(
        row.open, row.high, row.low, row.close, row.volume
    ) is None


__all__ = ["KrxBarProvider"]
