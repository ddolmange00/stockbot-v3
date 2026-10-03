"""KRX OHLCV 어댑터 — 일봉 universe 스냅샷 + per-ticker history(A-1).

**소스 재기준(DK-18 S8-b, 2026-09-03): KRX MDC 로그인·pykrx 제거.** 이 모듈은 더 이상 사설
라이브러리나 로그인 세션을 쓰지 않는다. 두 축의 소스는 다음과 같다.

| 축 | 1차 | 2차 | 조정 기준 |
|---|---|---|---|
| 전 종목 1일 스냅샷(`fetch_ohlcv_by_ticker`) | KRX Open API `sto/stk_bydd_trd`·`sto/ksq_bydd_trd`(키 방식·1콜/시장/일) | 로컬 아카이브 `krx_daily`(같은 Open API 정본의 적재분) | **미수정(원주가)** — Open API 는 그날 원시 체결값을 준다 |
| 1종목 기간 history(`fetch_ohlcv_history`) | 로컬 아카이브 `bars` 1d(수정계수 적용) | KIS 일봉(`FHKST03010100`) seam 주입 시 | **수정주가** |

라이브 실측(2026-09-03 read-only probe, basDd=20260902):
- KOSPI 943행·KOSDAQ 1,822행, 필드 `TDD_OPNPRC/HGPRC/LWPRC/CLSPRC·ACC_TRDVOL·ACC_TRDVAL·MKTCAP`,
  `ISU_CD` 는 6자리 단축코드. 시총 중앙값 KOSPI 2.25e11·KOSDAQ 7.24e10 KRW(원 단위 그대로).
- **미거래 종목은 가격 0 으로 온다**(KOSPI 32·KOSDAQ 89행) → 값을 그대로 보존하고 소비자의 기존
  유효성 게이트(`daily_bar_issue_values`)가 거른다(가공·삭제 금지, pykrx 시절과 동일 거동).
- **당일 장중·발행 전에는 0행**(20260903 11:37 KST 조회 = 0행). 휴장일도 0행이라 **0행만으로는
  둘을 구분할 수 없다** → 이 모듈은 0행을 '휴장'으로 승격하지 않는다(아래 계약).

빈 스냅샷 계약(§D 데이터 정직성): `{}` 는 **캘린더가 확인한 비거래일**에서만 나온다(주말 또는
XKRX 휴장일 — `trade.shared.kr_calendar`). 그 외에 1·2차 모두 데이터를 못 주면 `{}` 가 아니라
:class:`KrxDailySourceUnavailable`(code=SOURCE_STALE)을 올린다. 이유: (2026-10-04 퇴역한 per-date 원장 `MarketOhlcvCache` 처럼) 빈
스냅샷을 '확인된 비거래일'로 **영구 캐시**하는 소비자가 있으면, 발행 지연 하루를 `{}` 로 받으면 그날이 캘린더에서
조용히 사라진다.

장중 partial 봉: Open API 는 발행 후(EOD) 완료봉만 주므로 pykrx 시절의 "오늘 partial 포함" 위험은
사라졌다. 완료봉 anchor 규율(호출자의 latest_completed_date)은 그대로 유효하다.
"""
from __future__ import annotations

import logging
import math
import threading
from collections.abc import Callable, Iterable, Sequence
from concurrent.futures import ThreadPoolExecutor, as_completed
from concurrent.futures import TimeoutError as _FuturesTimeout
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any, TypeVar

from stockbot.markets.kr.sources.krx_openapi_client import (
    GetJson,
    KrxStockDaily,
    fetch_stock_daily,
    http_get_json,
)
from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values

_T = TypeVar("_T")
log = logging.getLogger(__name__)

# 주입 프레임(pandas)의 KRX 한글 컬럼명. 기본 소스는 더 이상 프레임을 쓰지 않지만, replay·테스트가
# 같은 모양의 프레임을 주입하므로 파서는 존치한다(계약 유지).
_COL_OPEN = "시가"
_COL_HIGH = "고가"
_COL_LOW = "저가"
_COL_CLOSE = "종가"
_COL_VOLUME = "거래량"
_COL_MCAP = "시가총액"
_COL_TURNOVER = "거래대금"  # 공식 체결대금(Σ 체결가x수량) — closexvolume 재계산보다 정확


class KrxOhlcvParseError(RuntimeError):
    """KRX OHLCV 프레임에 필수 컬럼이 없음(필드명 사고 방지, fail-loud)."""


class KrxDailySourceUnavailable(RuntimeError):
    """1·2차 소스 어느 쪽도 그 날짜를 주지 못했다 — 빈 스냅샷으로 강등하지 않는다.

    ``code`` = ``SOURCE_STALE``. ``asof`` = 아카이브가 실제로 가진 최신 거래일(없으면 None).
    ``reasons`` = 시도한 소스별 사유(예 ``openapi_key_absent``·``openapi_empty``·``archive_empty``).
    """

    code = "SOURCE_STALE"

    def __init__(
        self, date: str, market: str, *, asof: str | None, reasons: Sequence[str]
    ) -> None:
        self.date = date
        self.market = market
        self.asof = asof
        self.reasons = tuple(reasons)
        super().__init__(
            f"{self.code}: KR daily snapshot unavailable for {date}@{market} "
            f"(archive_asof={asof or 'none'}; tried={', '.join(self.reasons) or 'nothing'})"
        )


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
    """전 종목 1일치 **주입 프레임** → {티커: OhlcvSnapshotRow}(호출자가 fetch_fn 을 줄 때만 사용).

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
    """Scale an authoritative raw KRX envelope onto the adjusted-close axis (INJECTED frames only).

    Historical context for the injected two-frame path: ``pykrx(adjusted=True)`` was Naver-backed
    while ``adjusted=False`` was official KRX.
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
    """1종목 기간 **주입 프레임** → tuple[DailyBar] (chronological).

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


# --------------------------------------------------------------------------- #
# 소스 구성 — 부팅 1회 설치(라이브) / 테스트는 configure_daily_source 로 교체
# --------------------------------------------------------------------------- #

# 1종목 기간 history seam: (start, end, ticker) -> tuple[DailyBar, ...].
HistoryFetch = Callable[[str, str, str], tuple[DailyBar, ...]]


@dataclass(frozen=True)
class DailySourceConfig:
    """KR 일봉 소스 구성. 기본값 = 키 없음·기본 아카이브 경로·기본 HTTP 전송.

    ``openapi_key`` 는 **settings 로만** 넣는다(``KRX_OPENAPI_KEY``) — 이 모듈은 env 파일을 직접
    찾지 않는다(`.claude/rules/security.md` 명시경로 규율). 값은 로그·예외에 넣지 않는다.
    ``kis_history_fetch`` = 아카이브에 없는 종목·구간을 KIS 일봉으로 메우는 2차 seam(주입 없으면
    미사용). ``get_json`` 은 무네트워크 테스트 주입점이다.
    """

    openapi_key: str | None = None
    archive_db: str | Path | None = None
    get_json: GetJson | None = None
    kis_history_fetch: HistoryFetch | None = None


@dataclass(frozen=True)
class DailySnapshot:
    """한 번의 스냅샷 조회 결과 + 출처(정직 표기용).

    ``source`` = ``KRX_OPENAPI``(1차) · ``LOCAL_ARCHIVE``(2차·EOD 배치) ·
    ``NON_TRADING_DAY``(캘린더 확인 휴장 — rows 는 빈 dict) · ``INJECTED``(호출자 주입 fetch_fn).

    ``asof`` = **소스의 신선도 축**이고 ``rows`` 의 날짜가 아니다(S8-e 정정). 분기별로 뜻이 다르다:
    Open API 는 요청한 ``date`` 그대로(그 날짜를 라이브로 받았다는 뜻)이고, **아카이브는 그 DB 의
    수집 커버리지 끝**(``coverage_asof``)이라 요청 날짜보다 뒤일 수도 앞일 수도 있다 — rows 자체는
    두 분기 모두 요청한 ``date`` 의 행이다. 커버리지 끝을 쓰는 이유는 "이 소스가 어디까지 채워져
    있나"가 stale 판정에 필요한 사실이기 때문이다.
    ``stale`` = 라이브 1차가 아님(아카이브는 수동 EOD 갱신이라 항상 True).
    """

    rows: dict[str, OhlcvSnapshotRow]
    source: str
    asof: str | None = None
    stale: bool = False


_config = DailySourceConfig()
_config_lock = threading.Lock()
_archive: Any | None = None
_calendar: Any | None = None
_calendar_loaded = False


def configure_daily_source(config: DailySourceConfig) -> None:
    """소스 구성을 설치한다(부팅 1회 — live_providers/warmup CLI, 테스트는 픽스처).

    호출하지 않으면 키 없는 기본값이라 1차(Open API)는 건너뛰고 2차(로컬 아카이브)만 쓴다.
    설치된 아카이브 핸들은 경로가 바뀌면 폐기한다(테스트가 tmp DB 로 갈아끼울 수 있게).
    """
    global _config, _archive
    with _config_lock:
        previous = _config
        _config = config
        if _archive is not None and previous.archive_db != config.archive_db:
            try:
                _archive.close()
            except Exception:  # 닫기 실패가 재구성을 막지 않는다
                log.debug("archive_daily_source close failed on reconfigure", exc_info=True)
            _archive = None


def daily_source_config() -> DailySourceConfig:
    """현재 설치된 소스 구성(읽기 전용 조회 — 키 값은 소비자가 출력하지 않는다)."""
    return _config


def _archive_source() -> Any:
    """프로세스 공용 아카이브 핸들(스레드별 커넥션은 그 클래스가 소유)."""
    global _archive
    with _config_lock:
        if _archive is None:
            from stockbot.markets.kr.sources.archive_daily_source import ArchiveDailySource

            _archive = ArchiveDailySource(_config.archive_db)
        return _archive


def _kr_calendar() -> Any | None:
    """XKRX 휴장 캘린더(네트워크 0). 패키지 부재 → None(주말 판정만 사용)."""
    global _calendar, _calendar_loaded
    if not _calendar_loaded:
        from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none

        _calendar = xkrx_calendar_or_none()
        _calendar_loaded = True
    return _calendar


def is_confirmed_non_trading_day(date: str) -> bool:
    """캘린더가 **확인한** 비거래일이면 True. 모르면 False(= 빈 스냅샷 금지, 소스에 물어본다).

    주말은 캘린더 없이도 확정 사실이다. 평일은 XKRX 세션 테이블로만 확정하며, 패키지 부재나
    조회 범위 밖 날짜는 '모름'으로 둔다 — 모름을 휴장으로 승격하면 발행 지연이 영구 결손이 된다.
    """
    if datetime.strptime(date, "%Y%m%d").weekday() >= 5:
        return True
    cal = _kr_calendar()
    if cal is None:
        return False
    try:
        return not cal.is_open_day(date)
    except Exception:  # 범위 밖 날짜 등 — 모름(소스에 물어본다)
        log.debug("xkrx session lookup failed for %s", date, exc_info=True)
        return False


def snapshot_rows_from_open_api(records: Iterable[KrxStockDaily]) -> dict[str, OhlcvSnapshotRow]:
    """Open API 일별매매 레코드 → {티커: OhlcvSnapshotRow}. 값 가공 없음(정직).

    거래대금(ACC_TRDVAL)·시총(MKTCAP)은 KRX 공식값 그대로 싣고, 결손(None)만 NaN 으로 둔다.
    미거래 종목의 0 가격도 지우지 않는다 — 유효성 판정은 소비자의 기존 게이트가 한다.
    """
    out: dict[str, OhlcvSnapshotRow] = {}
    for record in records:
        ticker = record.symbol.strip()
        if not ticker:
            continue
        out[ticker] = OhlcvSnapshotRow(
            ticker=ticker,
            open=_nan_if_none(record.open),
            high=_nan_if_none(record.high),
            low=_nan_if_none(record.low),
            close=_nan_if_none(record.close),
            volume=_nan_if_none(record.volume),
            market_cap_krw=_nan_if_none(record.market_cap),
            turnover_krw=_nan_if_none(record.value_krw),
        )
    return out


def _nan_if_none(value: float | None) -> float:
    return math.nan if value is None else float(value)


def _open_api_rows(date: str, market: str, key: str) -> dict[str, OhlcvSnapshotRow]:
    """Open API 로 한 날짜 스냅샷(시장별 1콜). ``KR`` 은 두 시장 병합(2콜)."""
    from stockbot.markets.kr.sources.archive_daily_source import submarkets_for

    get_json = _config.get_json or http_get_json
    rows: dict[str, OhlcvSnapshotRow] = {}
    for sub in submarkets_for(market):
        rows.update(
            snapshot_rows_from_open_api(fetch_stock_daily(get_json, key, date, market=sub))
        )
    return rows


def fetch_ohlcv_by_ticker(
    date: str,
    market: str = "KOSPI",
    fetch_fn: Callable[[str, str], Any] | None = None,
) -> dict[str, OhlcvSnapshotRow]:
    """전 종목 1일치 OHLCV+시총 → {티커: OhlcvSnapshotRow} (미수정 원주가).

    date = YYYYMMDD, market ∈ {KOSPI, KOSDAQ, KR}. 1차 = KRX Open API, 2차 = 로컬 아카이브.
    ``fetch_fn`` 주입 시 그 프레임만 파싱한다(기존 계약 유지 — 테스트·replay).
    출처가 필요하면 :func:`fetch_ohlcv_by_ticker_with_source` 를 쓴다.
    """
    return fetch_ohlcv_by_ticker_with_source(date, market, fetch_fn=fetch_fn).rows


def fetch_ohlcv_by_ticker_with_source(
    date: str,
    market: str = "KOSPI",
    fetch_fn: Callable[[str, str], Any] | None = None,
) -> DailySnapshot:
    """:func:`fetch_ohlcv_by_ticker` + 출처(provenance). 소비자가 stale 을 표시할 수 있게 한다.

    순서: ①캘린더 확인 휴장 → 빈 스냅샷(네트워크 0) ②KRX Open API(키 있을 때) ③로컬 아카이브
    ④둘 다 실패 → :class:`KrxDailySourceUnavailable`(SOURCE_STALE). 어느 단계에서 왜 내려갔는지는
    ``reasons`` 와 경고 로그에 남는다(조용한 폴백 금지).
    """
    if fetch_fn is not None:
        return DailySnapshot(parse_ohlcv_by_ticker_frame(fetch_fn(date, market)), "INJECTED")

    if is_confirmed_non_trading_day(date):
        return DailySnapshot({}, "NON_TRADING_DAY")

    reasons: list[str] = []
    key = _config.openapi_key
    if key:
        try:
            rows = _open_api_rows(date, market, key)
            if rows:
                return DailySnapshot(rows, "KRX_OPENAPI", asof=date)
            reasons.append("openapi_empty")
            log.warning(
                "krx_daily_openapi_empty",
                extra={"date": date, "market": market},
            )
        except Exception as exc:  # 네트워크·인증·스키마 — 2차로 내려가되 사유를 남긴다
            reasons.append(f"openapi_error:{type(exc).__name__}")
            log.warning(
                "krx_daily_openapi_failed",
                extra={"date": date, "market": market, "error": str(exc)[:200]},
            )
    else:
        reasons.append("openapi_key_absent")

    asof: str | None = None
    try:
        archive = _archive_source()
        rows = archive.by_ticker(date, market)
        asof = archive.coverage_asof()
        if rows:
            log.warning(
                "krx_daily_archive_fallback",
                extra={
                    "date": date, "market": market, "rows": len(rows),
                    "archive_asof": asof, "reasons": reasons,
                },
            )
            return DailySnapshot(rows, "LOCAL_ARCHIVE", asof=asof, stale=True)
        reasons.append("archive_empty")
    except Exception as exc:
        reasons.append(f"archive_error:{type(exc).__name__}")
        log.warning(
            "krx_daily_archive_failed",
            extra={"date": date, "market": market, "error": str(exc)[:200]},
        )

    raise KrxDailySourceUnavailable(date, market, asof=asof, reasons=reasons)


def _default_history(start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
    """기본 history 소스 체인 — 로컬 아카이브(수정주가) → KIS seam(구성 시) → 빈 tuple.

    아카이브 자체가 없으면(파일 부재·열기 실패) 조용히 비우지 않고 KIS seam 이 없을 때 예외를
    올린다 — '데이터가 없는 종목'과 '소스가 없는 프로세스'는 다른 사실이다.
    """
    from stockbot.markets.kr.sources.archive_daily_source import ArchiveUnavailable

    kis = _config.kis_history_fetch
    try:
        bars = _archive_source().history(start, end, ticker)
    except ArchiveUnavailable:
        if kis is None:
            raise
        log.warning(
            "krx_history_archive_unavailable_using_kis",
            extra={"symbol": ticker, "start": start, "end": end},
        )
        return tuple(kis(start, end, ticker))
    if bars:
        return bars
    if kis is not None:
        return tuple(kis(start, end, ticker))
    return ()


def fetch_ohlcv_history(
    start: str,
    end: str,
    ticker: str,
    fetch_fn: Callable[..., Any] | None = None,
    raw_fetch_fn: Callable[..., Any] | None = None,
) -> tuple[DailyBar, ...]:
    """1종목 기간 일봉 → tuple[DailyBar] (오래된→최신, **수정주가**).

    start/end = YYYYMMDD(양끝 포함). 기본 소스 = 로컬 아카이브 ``bars`` 1d(수정계수 적용,
    ``ArchiveBarSource`` 가 규율 소유). 아카이브가 그 종목·구간을 못 주면 구성에 KIS 일봉 seam
    (``DailySourceConfig.kis_history_fetch`` — ``FHKST03010100``)이 있을 때만 그쪽으로 내려간다.
    둘 다 없으면 **빈 tuple**(정직한 부재 — 미상장·폐지·미수집; 소비자는 이미 per-symbol fail-soft).

    ``fetch_fn`` 주입 시에는 기존 프레임 파싱 경로를 그대로 쓴다(수정/원본 2프레임 복구 포함).
    ``raw_fetch_fn`` 은 그 경로 전용이며 기본 소스에는 관여하지 않는다(아카이브가 이미 정본 수정주가).
    """
    if fetch_fn is None:
        return _default_history(start, end, ticker)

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

    기본 history 소스(로컬 아카이브)는 **스레드별 sqlite 커넥션**을 열므로 병렬 호출이 안전하다
    (``ArchiveDailySource`` — sqlite 객체의 스레드 간 공유 금지 제약을 그 계층이 흡수). 순차로
    500종목을 도는 RS/factor build 를 병렬로 단축한다.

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
    "DailySnapshot",
    "DailySourceConfig",
    "HistoryFetch",
    "KrxDailySourceUnavailable",
    "KrxOhlcvParseError",
    "KrxOhlcvQualityError",
    "OhlcvSnapshotRow",
    "configure_daily_source",
    "daily_source_config",
    "fetch_ohlcv_by_ticker",
    "fetch_ohlcv_by_ticker_with_source",
    "fetch_ohlcv_history",
    "fetch_symbols_concurrent",
    "is_confirmed_non_trading_day",
    "parse_ohlcv_by_ticker_frame",
    "parse_ohlcv_history_frame",
    "snapshot_rows_from_open_api",
]
