"""KRX OHLCV 어댑터 — 일봉 universe 스냅샷 + per-ticker history(A-1).

`krx_universe` 동형: **순수 파서**(라이브 실측 컬럼·fail-loud) + **thin fetch_fn 주입 래퍼**.
authed KRX 세션 선행(`krx_session.authenticate_krx`).

라이브 실측(2026-06-02 authed probe):
- `get_market_ohlcv_by_ticker(date, market)` → 전 종목 1일치, index=티커,
  컬럼 [시가,고가,저가,종가,거래량,거래대금,등락률,**시가총액**]. 단일 호출로 OHLCV+시총.
- `get_market_ohlcv_by_date(from, to, ticker)` → 1종목 기간, index=날짜(datetime64 오름차순),
  컬럼 [시가,고가,저가,종가,거래량,등락률] (시총/거래대금 없음). 기본 `adjusted=True`(Naver,
  수정주가 — split/액면 보정 = VCP 등 가격 패턴에 정확).
- 장중에는 둘 다 **오늘 partial 봉 포함** → 완료봉 지표는 호출자가 오늘 봉 제외(provider 책임).
"""
from __future__ import annotations

import math
from collections.abc import Callable, Iterable
from concurrent.futures import ThreadPoolExecutor, as_completed
from concurrent.futures import TimeoutError as _FuturesTimeout
from dataclasses import dataclass
from typing import Any, TypeVar

from trade.observe.market_data.daily_bar import DailyBar

_T = TypeVar("_T")

# 라이브 실측 컬럼명 (KRX 한글)
_COL_OPEN = "시가"
_COL_HIGH = "고가"
_COL_LOW = "저가"
_COL_CLOSE = "종가"
_COL_VOLUME = "거래량"
_COL_MCAP = "시가총액"
_COL_TURNOVER = "거래대금"  # 공식 체결대금(Σ 체결가x수량) — closexvolume 재계산보다 정확


class KrxOhlcvParseError(RuntimeError):
    """KRX OHLCV 프레임에 필수 컬럼이 없음(필드명 사고 방지, fail-loud)."""


@dataclass(frozen=True)
class OhlcvSnapshotRow:
    """전 종목 1일치 OHLCV 스냅샷의 한 종목(시총 포함)."""

    ticker: str
    open: float
    high: float
    low: float
    close: float
    volume: float
    market_cap_krw: float
    turnover_krw: float = math.nan  # 공식 거래대금. 결손/구프레임 → NaN(호출자 fallback)


def _to_float(value: object) -> float:
    """숫자/문자 → float. 변환 불가/결손 → NaN(날조 금지, 호출자가 isfinite로 제외)."""
    if value is None:
        return math.nan
    try:
        return float(value)
    except (TypeError, ValueError):
        try:
            return float(str(value).replace(",", "").strip())
        except (TypeError, ValueError):
            return math.nan


def parse_ohlcv_by_ticker_frame(df: Any) -> dict[str, OhlcvSnapshotRow]:
    """pykrx get_market_ohlcv_by_ticker 프레임 → {티커: OhlcvSnapshotRow}.

    필수 컬럼: 시가/고가/저가/종가/거래량/시가총액. 부재 → KrxOhlcvParseError.
    빈 프레임 → {}. 결손 셀은 NaN 보존(provider가 isfinite로 제외, 날조 금지).
    """
    if getattr(df, "empty", False):
        return {}

    columns = list(getattr(df, "columns", []))
    required = (_COL_OPEN, _COL_HIGH, _COL_LOW, _COL_CLOSE, _COL_VOLUME, _COL_MCAP)
    missing = [c for c in required if c not in columns]
    if missing:
        raise KrxOhlcvParseError(
            f"KRX ohlcv-by-ticker frame missing required column(s) {missing}; "
            f"got columns {columns}"
        )

    o, h, low_s, c = df[_COL_OPEN], df[_COL_HIGH], df[_COL_LOW], df[_COL_CLOSE]
    v, cap = df[_COL_VOLUME], df[_COL_MCAP]
    # 거래대금은 by_ticker 프레임에 있으나(라이브 실측 line 8), 스키마 드리프트 대비 OPTIONAL 파싱:
    # 부재 시 NaN → universe_filter 가 closexvolume 로 graceful fallback(스캔 무중단, 기존 동작 보존).
    turn = df[_COL_TURNOVER] if _COL_TURNOVER in columns else None

    out: dict[str, OhlcvSnapshotRow] = {}
    for ticker in df.index:
        key = str(ticker).strip()
        out[key] = OhlcvSnapshotRow(
            ticker=key,
            open=_to_float(o[ticker]),
            high=_to_float(h[ticker]),
            low=_to_float(low_s[ticker]),
            close=_to_float(c[ticker]),
            volume=_to_float(v[ticker]),
            market_cap_krw=_to_float(cap[ticker]),
            turnover_krw=_to_float(turn[ticker]) if turn is not None else math.nan,
        )
    return out


def parse_ohlcv_history_frame(df: Any) -> tuple[DailyBar, ...]:
    """pykrx get_market_ohlcv_by_date 프레임 → tuple[DailyBar] (chronological).

    필수 컬럼: 시가/고가/저가/종가/거래량. 부재 → KrxOhlcvParseError. 빈 → ().
    OHLC 유한·양수 + volume 유한·비음 행만 keep(깨진 행 skip, kis_daily_records 동형).
    date = index(datetime64 또는 str) → YYYYMMDD. 오름차순 보장(정렬).
    """
    if getattr(df, "empty", False):
        return ()

    columns = list(getattr(df, "columns", []))
    required = (_COL_OPEN, _COL_HIGH, _COL_LOW, _COL_CLOSE, _COL_VOLUME)
    missing = [c for c in required if c not in columns]
    if missing:
        raise KrxOhlcvParseError(
            f"KRX ohlcv-by-date frame missing required column(s) {missing}; "
            f"got columns {columns}"
        )

    o, h, low_s, c = df[_COL_OPEN], df[_COL_HIGH], df[_COL_LOW], df[_COL_CLOSE]
    v = df[_COL_VOLUME]

    bars: list[DailyBar] = []
    for idx in df.index:
        date = _index_to_yyyymmdd(idx)
        if date is None:
            continue
        ov, hv, lv, cv, vv = (
            _to_float(o[idx]), _to_float(h[idx]), _to_float(low_s[idx]),
            _to_float(c[idx]), _to_float(v[idx]),
        )
        if not all(math.isfinite(x) for x in (ov, hv, lv, cv, vv)):
            continue
        if ov <= 0 or hv <= 0 or lv <= 0 or cv <= 0 or vv < 0:
            continue
        bars.append(DailyBar(date=date, open=ov, high=hv, low=lv, close=cv, volume=vv))

    bars.sort(key=lambda b: b.date)  # 오름차순 보장(detector 계약)
    return tuple(bars)


def _index_to_yyyymmdd(idx: object) -> str | None:
    """datetime/Timestamp/str index → YYYYMMDD. 파싱 불가 → None(행 skip)."""
    strftime = getattr(idx, "strftime", None)
    if callable(strftime):
        return strftime("%Y%m%d")
    s = str(idx).strip()
    digits = s.replace("-", "")
    if len(digits) == 8 and digits.isdigit():
        return digits
    return None


def fetch_ohlcv_by_ticker(
    date: str,
    market: str = "KOSPI",
    fetch_fn: Callable[[str, str], Any] | None = None,
) -> dict[str, OhlcvSnapshotRow]:
    """라이브 전 종목 1일치 OHLCV+시총 fetch → {티커: OhlcvSnapshotRow}.

    date = YYYYMMDD, market ∈ {KOSPI, KOSDAQ, ...}(pykrx market — KR 매핑은 호출자).
    authed KRX 세션 선행. fetch_fn 주입 시 pykrx 우회(테스트). 기본 = pykrx
    get_market_ohlcv_by_ticker(date, market).
    """
    if fetch_fn is None:
        from pykrx import stock

        fetch_fn = stock.get_market_ohlcv_by_ticker

    return parse_ohlcv_by_ticker_frame(fetch_fn(date, market))


def fetch_ohlcv_history(
    start: str,
    end: str,
    ticker: str,
    fetch_fn: Callable[..., Any] | None = None,
) -> tuple[DailyBar, ...]:
    """라이브 1종목 기간 일봉 history → tuple[DailyBar] (chronological, 수정주가).

    start/end = YYYYMMDD. authed KRX 세션 선행. fetch_fn 주입 시 pykrx 우회(테스트).
    기본 = pykrx get_market_ohlcv_by_date(start, end, ticker)(adjusted=True 기본 = 수정주가).
    """
    if fetch_fn is None:
        from pykrx import stock

        fetch_fn = stock.get_market_ohlcv_by_date

    return parse_ohlcv_history_frame(fetch_fn(start, end, ticker))


def fetch_symbols_concurrent(
    symbols: Iterable[str],
    fetch_one: Callable[[str], _T | None],
    *,
    max_workers: int,
    budget_s: float,
) -> tuple[dict[str, _T], bool, int]:
    """심볼별 ``fetch_one(symbol) -> value | None`` 을 I/O 병렬로 수행 → {symbol: value}.

    per-symbol 수정주가 fetch는 naver 경유(호출당 ``requests.Session()`` = 스레드 안전)라 병렬화해도
    안전하다. 순차(500종목 x ~1s)로 ~10분 걸리던 RS/factor build를 병렬로 단축한다.

    Returns ``(results, budget_hit, fetched)``:
      · results = 성공(None 아님)만. fetched = budget 내 완료(수집)된 future 수.
      · ``as_completed(timeout=budget_s)`` 로 wall-clock 상한 — 초과 시 budget_hit=True, 미완료 future는
        cancel하고 **대기하지 않는다**(``shutdown(wait=False, cancel_futures=True)``). 진행 중 워커는
        background에서 per-request timeout(scan_runner가 주입) 내 종료된다.
    ``fetch_one`` 은 fail-soft(예외/None 허용)여야 한다 — 한 종목 실패가 전체를 깨지 않도록.
    """
    syms = list(symbols)
    results: dict[str, _T] = {}
    fetched = 0
    if not syms:
        return results, False, fetched
    workers = max(1, min(max_workers, len(syms)))
    budget_hit = False
    ex = ThreadPoolExecutor(max_workers=workers, thread_name_prefix="ohlcv")
    futs = {ex.submit(fetch_one, s): s for s in syms}
    try:
        for fut in as_completed(futs, timeout=budget_s):
            fetched += 1
            try:
                val = fut.result()
            except Exception:  # fetch_one이 fail-soft여도 방어 — 한 종목 예외가 수집을 깨지 않게
                val = None
            if val is not None:
                results[futs[fut]] = val
    except _FuturesTimeout:
        budget_hit = True
    finally:
        ex.shutdown(wait=False, cancel_futures=True)
    return results, budget_hit, fetched


__all__ = [
    "KrxOhlcvParseError",
    "OhlcvSnapshotRow",
    "fetch_ohlcv_by_ticker",
    "fetch_ohlcv_history",
    "fetch_symbols_concurrent",
    "parse_ohlcv_by_ticker_frame",
    "parse_ohlcv_history_frame",
]
