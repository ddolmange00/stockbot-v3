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

import logging
import math
from collections.abc import Callable, Iterable
from concurrent.futures import ThreadPoolExecutor, as_completed
from concurrent.futures import TimeoutError as _FuturesTimeout
from dataclasses import dataclass
from typing import Any, TypeVar

from trade.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values

_T = TypeVar("_T")
log = logging.getLogger(__name__)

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


class KrxOhlcvQualityError(KrxOhlcvParseError):
    """Adjusted history contains a traded row that needs authoritative repair."""

    def __init__(self, issues: tuple[tuple[str, str], ...]) -> None:
        self.issues = issues
        rendered = ", ".join(f"{date}:{code}" for date, code in issues[:8])
        suffix = "..." if len(issues) > 8 else ""
        super().__init__(f"KRX adjusted OHLCV quality violation(s): {rendered}{suffix}")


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


def _history_rows_by_date(df: Any) -> dict[str, tuple[float, float, float, float, float]]:
    """Return parseable raw cells keyed by date; structural checks stay in the caller."""
    if getattr(df, "empty", False):
        return {}
    columns = list(getattr(df, "columns", []))
    required = (_COL_OPEN, _COL_HIGH, _COL_LOW, _COL_CLOSE, _COL_VOLUME)
    if any(column not in columns for column in required):
        return {}
    out: dict[str, tuple[float, float, float, float, float]] = {}
    for idx in df.index:
        date = _index_to_yyyymmdd(idx)
        if date is None:
            continue
        out[date] = tuple(_to_float(df[column][idx]) for column in required)  # type: ignore[assignment]
    return out


def _repair_adjusted_row_from_raw(
    adjusted: tuple[float, float, float, float, float],
    raw: tuple[float, float, float, float, float] | None,
) -> tuple[float, float, float, float, float] | None:
    """Scale an authoritative raw KRX envelope onto the adjusted-close axis.

    ``pykrx(adjusted=True)`` is Naver-backed while ``adjusted=False`` is official KRX.
    The adjusted close is retained as the price-axis anchor; the official raw OHLC
    envelope is multiplied by ``adjusted_close / raw_close``.  This preserves split
    adjustment instead of mixing raw pre-split prices into an adjusted series.
    """
    if raw is None:
        return None
    _, _, _, adjusted_close, _ = adjusted
    raw_open, raw_high, raw_low, raw_close, raw_volume = raw
    if daily_bar_issue_values(raw_open, raw_high, raw_low, raw_close, raw_volume) is not None:
        return None
    if not math.isfinite(adjusted_close) or adjusted_close <= 0.0:
        return None
    factor = adjusted_close / raw_close
    repaired = (
        raw_open * factor,
        raw_high * factor,
        raw_low * factor,
        adjusted_close,
        raw_volume,
    )
    return repaired if daily_bar_issue_values(*repaired) is None else None


def parse_ohlcv_history_frame(
    df: Any,
    *,
    authoritative_raw_frame: Any | None = None,
) -> tuple[DailyBar, ...]:
    """pykrx get_market_ohlcv_by_date 프레임 → tuple[DailyBar] (chronological).

    필수 컬럼: 시가/고가/저가/종가/거래량. 부재 → KrxOhlcvParseError. 빈 → ().
    거래 없는 0봉은 제외한다. 거래가 있는 손상 행은 조용히 버리지 않고 품질 오류를 낸다.
    ``authoritative_raw_frame`` 이 있으면 공식 KRX 원봉을 수정종가 축으로 환산해 해당 날짜만 복구한다.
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

    raw_by_date = _history_rows_by_date(authoritative_raw_frame)
    bars_by_date: dict[str, DailyBar] = {}
    issues: list[tuple[str, str]] = []
    for idx in df.index:
        date = _index_to_yyyymmdd(idx)
        if date is None:
            issues.append((str(idx), "DATE_INVALID"))
            continue
        values = (
            _to_float(o[idx]), _to_float(h[idx]), _to_float(low_s[idx]),
            _to_float(c[idx]), _to_float(v[idx]),
        )
        ov, hv, lv, cv, vv = values
        # Naver carries the last close through suspended/no-trade dates with zero O/H/L/V.
        # Those are not exchange bars and must not be fabricated into the trading calendar.
        if vv == 0.0 and ov == 0.0 and hv == 0.0 and lv == 0.0:
            continue
        issue = daily_bar_issue_values(*values)
        if issue is not None:
            repaired = _repair_adjusted_row_from_raw(values, raw_by_date.get(date))
            if repaired is None:
                issues.append((date, issue))
                continue
            ov, hv, lv, cv, vv = repaired
        bar = DailyBar(date=date, open=ov, high=hv, low=lv, close=cv, volume=vv)
        previous = bars_by_date.get(date)
        if previous is not None and previous != bar:
            issues.append((date, "DUPLICATE_DATE_CONFLICT"))
            continue
        bars_by_date[date] = bar

    if issues:
        raise KrxOhlcvQualityError(tuple(issues))
    return tuple(bars_by_date[date] for date in sorted(bars_by_date))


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
    raw_fetch_fn: Callable[..., Any] | None = None,
) -> tuple[DailyBar, ...]:
    """라이브 1종목 기간 일봉 history → tuple[DailyBar] (chronological, 수정주가).

    start/end = YYYYMMDD. authed KRX 세션 선행. fetch_fn 주입 시 pykrx 우회(테스트).
    기본 = pykrx get_market_ohlcv_by_date(start, end, ticker)(adjusted=True 기본 = 수정주가).
    """
    using_default = fetch_fn is None
    if using_default:
        from pykrx import stock

        fetch_fn = stock.get_market_ohlcv_by_date
        raw_fetch_fn = raw_fetch_fn or (
            lambda fromdate, todate, symbol: stock.get_market_ohlcv_by_date(
                fromdate, todate, symbol, adjusted=False
            )
        )

    adjusted_frame = fetch_fn(start, end, ticker)
    try:
        return parse_ohlcv_history_frame(adjusted_frame)
    except KrxOhlcvQualityError as first_error:
        if raw_fetch_fn is None:
            raise
        raw_frame = raw_fetch_fn(start, end, ticker)
        repaired = parse_ohlcv_history_frame(
            adjusted_frame,
            authoritative_raw_frame=raw_frame,
        )
        log.warning(
            "krx_adjusted_history_repaired",
            extra={
                "symbol": ticker,
                "repair_count": len(first_error.issues),
                "repair_dates": [date for date, _ in first_error.issues[:8]],
                "repair_source": "krx_official_raw_scaled",
            },
        )
        return repaired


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
    "KrxOhlcvQualityError",
    "OhlcvSnapshotRow",
    "fetch_ohlcv_by_ticker",
    "fetch_ohlcv_history",
    "fetch_symbols_concurrent",
    "parse_ohlcv_by_ticker_frame",
    "parse_ohlcv_history_frame",
]
