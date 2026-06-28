"""진입 위치 차트용 일봉 OHLCV 소스 (대시보드 read-only 보조·S6b).

스캐너의 종목명 resolver(``ticker_names.TickerNameResolver``)와 **같은 무인증 공개 소스(pykrx)**를 쓴다 —
대시보드는 비밀값을 읽지 않으므로(app.py 설계 불변) KIS 앱키 대신 pykrx 일봉을 캔들 소스로 삼는다(시크릿 0).

설계 (대시보드 응답을 절대 막지 않음 — ticker_names 패턴 동형):
  · 메모리 캐시(프로세스 수명). 일봉은 ``fetched_day`` 로 하루 1회만 갱신(장중 stale 허용 — 일봉 차트라 무해).
  · 미적재 심볼은 **백그라운드 daemon 스레드**에서 pykrx로 받아 캐시에 채운다. 요청 경로는 캐시만 읽고
    미적재는 ``pending``(빈 candles·offline-honest) 반환 → pykrx가 느리거나 죽어도 대시보드는 안 막힌다.
    다음 갱신(10s)에 캔들이 채워져 보인다.
  · fetch 함수는 주입 가능(테스트는 pykrx 네트워크 없이 mock). 영구 실패 심볼은 cooldown(thread churn 방지).
  · 날조 금지: 데이터 없으면 빈 candles + available=False(가짜 캔들 생성 안 함).
"""
from __future__ import annotations

import threading
import time
from collections.abc import Callable
from datetime import UTC, datetime, timedelta

_CODE_LEN = 6
_FAIL_COOLDOWN_S = 300.0
_DEFAULT_DAYS = 160  # 캔들 조회 기간(거래일 ~110)

Candle = dict[str, float | str]
FetchFn = Callable[[str, str, str], list[Candle]]


def _pykrx_fetch(symbol: str, fromdate: str, todate: str) -> list[Candle]:
    """pykrx 일봉 → [{time(YYYY-MM-DD), open, high, low, close, volume}]. 실패 시 빈 리스트(fail-soft)."""
    from pykrx import stock  # lazy: import 자체가 느릴 수 있어 백그라운드에서만
    df = stock.get_market_ohlcv(fromdate, todate, symbol)
    if df is None or df.empty:
        return []
    out: list[Candle] = []
    # 컬럼: 시가/고가/저가/종가/거래량 (한글). index = Timestamp.
    for idx, row in df.iterrows():
        try:
            o, h, low, c = float(row["시가"]), float(row["고가"]), float(row["저가"]), float(row["종가"])
            v = float(row["거래량"])
        except (KeyError, TypeError, ValueError):
            continue
        if not (o > 0 and h > 0 and low > 0 and c > 0):
            continue  # 휴장/결측 봉 skip(날조 금지)
        date = idx.strftime("%Y-%m-%d") if hasattr(idx, "strftime") else str(idx)[:10]
        out.append({"time": date, "open": o, "high": h, "low": low, "close": c, "volume": v})
    out.sort(key=lambda r: r["time"])  # 오름차순(차트 계약)
    return out


class StockChartReader:
    def __init__(
        self,
        *,
        fetch_fn: FetchFn | None = None,
        days: int = _DEFAULT_DAYS,
        now_fn: Callable[[], datetime] | None = None,
    ) -> None:
        self._fetch = fetch_fn or _pykrx_fetch
        self._days = days
        self._now = now_fn or (lambda: datetime.now(UTC))
        self._cache: dict[str, list[Candle]] = {}
        self._fetched_day: dict[str, str] = {}  # symbol -> YYYY-MM-DD(마지막 적재일·일1회 갱신)
        self._inflight: set[str] = set()
        self._failed_at: dict[str, float] = {}
        self._lock = threading.Lock()

    def candles(self, symbol: str) -> dict[str, object]:
        """{symbol, candles, available, source}. 미적재면 빈 candles + 백그라운드 적재 트리거(논블로킹)."""
        code = str(symbol or "").strip()
        today = self._now().strftime("%Y-%m-%d")
        trigger = False
        out_candles: list[Candle] = []
        source = "pending"
        with self._lock:
            cached = self._cache.get(code)
            fresh = cached is not None and self._fetched_day.get(code) == today
            if cached is not None:
                out_candles = cached
                source = "cache"
            now = time.monotonic()
            if (not fresh and len(code) == _CODE_LEN and code.isdigit()
                    and code not in self._inflight
                    and now - self._failed_at.get(code, -1e18) > _FAIL_COOLDOWN_S):
                self._inflight.add(code)
                trigger = True
        if trigger:
            try:
                threading.Thread(target=self._fetch_bg, args=(code, today), daemon=True).start()
            except RuntimeError:
                with self._lock:
                    self._inflight.discard(code)
        return {
            "symbol": code,
            "candles": out_candles,
            "available": bool(out_candles),
            "source": source,
        }

    def _fetch_bg(self, code: str, today: str) -> None:
        fromdate = (self._now() - timedelta(days=self._days)).strftime("%Y%m%d")
        todate = self._now().strftime("%Y%m%d")
        candles: list[Candle] = []
        try:
            candles = self._fetch(code, fromdate, todate) or []
        except Exception:
            candles = []
        with self._lock:
            if candles:
                self._cache[code] = candles
                self._fetched_day[code] = today
            else:
                self._failed_at[code] = time.monotonic()
            self._inflight.discard(code)


__all__ = ["StockChartReader"]
