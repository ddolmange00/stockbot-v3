"""Finnhub read-only client — 5종 데이터 API 중 선정(us_flow/data_apis.md §0 판정).

owner 확정(2026-07-18): 데이터 클라이언트는 us_trade 에 구축(나중에 미장 트레이딩 이어서),
국장(trade/)은 이걸 import 해 소비한다 — 방향은 KR→US **read-only provider 한정**.

지금 국장이 소비하는 두 축(data_apis.md §5):
  1. **전일 미장 컨텍스트** — 무료 티어는 지수(SPX/DJI/IXIC) 직접이 유료라(라이선스, §1 대전제)
     ETF 프록시(SPY→S&P500·DIA→다우·QQQ→나스닥100)로 우회한다. ``/quote`` 1콜이 현재가(c)·
     전일종가(pc)·등락률(dp)·당일 시고저(o/h/l)·스탬프(t)를 전부 반환 → 3콜로 아침 컨텍스트 완성.
     ⚠️ QQQ = 나스닥100 이지 나스닥 종합(IXIC)이 아니다 — 라벨을 "나스닥100(QQQ)" 로 정직 표기
     (등락률 상관은 매우 높음). 진짜 지수 직접은 KIS ``FHKST03030100``(1순위·별도 probe)이 담당.
  2. **미장 뉴스 헤드라인** — ``/news?category=general``(시장 전체·무료 60콜/분). 트럼프 발언 등
     매크로 촉매의 원천. 감성분석은 무료 아님(라벨 없이 헤드라인만 — 해석은 소비자 몫).

세션 의미론(owner 지적 2026-07-18 — "토요일 새벽에 미장이 실시간으로 움직인다"):
  ``/quote`` 의 ``pc``(previous close)는 **세션 기준**이다 — 미장 장중(예: KST 토 04:00 = ET 금
  15:00)에 호출하면 c=진행 중 현재가, pc=목요일 종가다. "전일 마감 미장"이 필요한 소비자는
  ``us_market_clock``(us_trade 기존 세션 SSOT)으로 장중/마감을 판별해 라벨을 붙여야 한다 —
  이 클라이언트는 관측 사실(c/pc/t)만 전달하고 세션 판정은 하지 않는다(단일 책임).

규율(V3 provider 관례 미러 — us_sector_provider 동형):
  - 순수 파서(parse_*) + 주입 가능 fetch(network-free 테스트) + **fail-soft 소비 전제**
    (fetch/파싱 실패 = None/[] 반환 → 소비자는 그 축 결측으로 정직 처리, 스캔/브리핑 불사).
  - 키는 caller 가 Settings 에서 읽어 주입(``FINNHUB_API_KEY``) — 이 모듈은 os.environ 무접촉.
  - 무료 60콜/분 대비 일 브리핑은 ETF 14+뉴스+예정실적 1콜에 화면 표시 후보의 과거 실적을
    최대 12 unique-symbol 콜로 붙인다(최대 28콜 bounded burst). 자체 스로틀은 아직 불요하며,
    미장 트레이딩 확장 시(다종목 폴) rate limiter 를 그때 단다(§7-6 지금 불필요한 구조 금지).
"""
from __future__ import annotations

import logging
import math
import threading
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import httpx

from stockbot.shared.utils.rate_window import shared_window

logger = logging.getLogger(__name__)

_BASE_URL = "https://finnhub.io/api/v1"
_TIMEOUT_SEC = 10.0
# 연간 재무 스냅샷 깊이 — series.annual 은 통화 중립 비율만이라(SU-2) EPS 추세를 몇 년 보여주는
# 용도. 절대 금액·분기 정본은 SEC(SU-3). 3년이면 EPS 방향이 읽히고 표가 넘치지 않는다.
_ANNUAL_MAX_YEARS = 3
# ⚠️ 토큰 전달 = query ``token`` 파라미터(``_default_fetch``). httpx INFO 싱크는 요청 URL 을 찍으므로
# 그대로 두면 **키가 로그에 남는다** — 이 클라이언트를 쓰는 프로세스는 httpx 로거를 WARNING 으로
# 낮춰야 한다(scripts/analyze_stock.py 이미 조치 · us_market_brief 소비 경로 동일).

# 전일 미장 컨텍스트용 ETF 프록시 (data_apis.md §1 — 지수 직접은 무료 불가·KIS 소관).
# 라벨은 소비자 표시용 정직 표기(QQQ = 나스닥100 ≠ 나스닥 종합).
US_INDEX_PROXIES: tuple[tuple[str, str], ...] = (
    ("SPY", "S&P500(SPY)"),
    ("DIA", "다우(DIA)"),
    ("QQQ", "나스닥100(QQQ)"),
)

# 미장 섹터 로테이션 프록시(owner 2026-07-19 "어느 섹터가 핫했나") — SPDR 섹터 ETF 11종 전수.
# 등락률 크로스섹션 = 섹터 상대 강도(수급 달러플로 데이터는 무료 부재 — 가격 퍼포먼스가 정직 프록시,
# 부재 데이터 날조 금지). KR sector_rs 와 동형 사상(랭킹 크로스섹션·표시/컨텍스트 soft).
US_SECTOR_ETFS: tuple[tuple[str, str], ...] = (
    ("XLK", "기술"), ("XLF", "금융"), ("XLE", "에너지"), ("XLV", "헬스케어"),
    ("XLY", "경기소비"), ("XLP", "필수소비"), ("XLI", "산업재"), ("XLU", "유틸리티"),
    ("XLB", "소재"), ("XLRE", "리츠"), ("XLC", "커뮤니케이션"),
)


@dataclass(frozen=True)
class UsQuote:
    """Finnhub ``/quote`` 1건 — 관측 사실만(세션 판정은 소비자·us_market_clock 소관)."""

    symbol: str
    label: str            # 표시용 정직 라벨("나스닥100(QQQ)" 등)
    current: float        # c — 장중이면 진행 중 가격, 마감이면 종가
    prev_close: float     # pc — 직전 완료 세션 종가
    change_pct: float     # dp — c 대비 pc 등락률(%)
    day_open: float | None
    day_high: float | None
    day_low: float | None
    ts_epoch: int | None  # t — 마지막 체결 unix epoch(초). 세션 판별·나이 계산 입력


@dataclass(frozen=True)
class UsNewsItem:
    """Finnhub ``/news`` · ``/company-news`` 1건 — 헤드라인만(감성 라벨 없음·해석은 소비자).

    시장 전체 뉴스와 종목 뉴스는 응답 형상이 같다(실측 2026-08-05 probe: 두 엔드포인트 모두
    ``headline``/``source``/``datetime``/``url``/``summary`` 키) — 그래서 :func:`parse_news`
    하나가 둘 다 파싱한다.
    """

    headline: str
    source: str
    ts_epoch: int
    url: str
    summary: str


@dataclass(frozen=True)
class UsAnnualFinancial:
    """``/stock/metric`` ``series.annual`` 한 회계연도 — 통화 중립 비율만(절대 금액은 무료 부재).

    Finnhub 무료 series.annual 은 매출/이익의 **절대 금액을 주지 않는다**(실측 2026-08-05: eps·
    roa·grossMargin·currentRatio 등 비율/주당값만). 그래서 여기 담는 값은 전부 통화 중립이라
    재무 탭이 원화 포맷터로 렌더해도 자릿수가 틀리지 않는다(절대 금액 축은 SEC EDGAR·SU-3).
    비율은 Finnhub 가 **분수**(netMargin 0.2692)로 주므로 소비자가 ×100 한다.
    """

    fiscal_year: int
    period_end: str            # YYYY-MM-DD (회계연도 종료일)
    eps: float | None
    roa: float | None          # 분수(0.xx)
    gross_margin: float | None  # 분수(0.xx)


@dataclass(frozen=True)
class UsBasicFinancials:
    """``/stock/metric?metric=all`` 요약 — 밸류에이션 비율 + 연간 스냅샷(실측 2026-08-05 probe).

    ``market_cap_musd`` = Finnhub ``marketCapitalization`` 로 **백만 달러 단위**다(AAPL 4,518,066.5 =
    $4.518T) — 달러 절대값이 필요한 소비자는 ×1e6 한다. ``pe_ttm``/``pb_annual``/``eps_ttm`` 은
    Finnhub 가 미리 계산해 준 비율이라 소비자가 자체 재계산하지 않고 그대로 스탬프한다(단위 재조정
    landmine 회피 · KIS pbr 처방과 반대: KIS 는 산출 근거 불명이라 직수입 금지였으나 Finnhub 는
    표준 TTM/연간 정의가 문서로 고정).
    """

    symbol: str
    pe_ttm: float | None
    pe_annual: float | None
    pb_annual: float | None
    eps_ttm: float | None
    eps_annual: float | None
    market_cap_musd: float | None   # 백만 달러(raw Finnhub)
    week52_high: float | None
    week52_low: float | None
    annual: tuple[UsAnnualFinancial, ...]  # 최신 회계연도부터(NEWEST-FIRST)


@dataclass(frozen=True)
class UsCompanyProfile:
    """``/stock/profile2`` — 회사 메타(실측 2026-08-05 probe). 사업 개요의 최소 축.

    ``share_outstanding`` 은 **백만 주 단위**(AAPL 14,687.36). ``market_cap_musd`` 도 백만 달러.
    사업 본문(10-K Item 1)은 SEC(SU-3b) 소관 — 여기서는 산업/거래소/IPO/웹 메타만.
    """

    symbol: str
    name: str
    exchange: str
    industry: str
    market_cap_musd: float | None
    weburl: str
    ipo: str
    country: str
    currency: str
    share_outstanding: float | None  # 백만 주


@dataclass(frozen=True)
class UsRecommendation:
    """``/stock/recommendation`` 한 달치 애널리스트 의견 **집계 카운트**(실측 2026-08-05 probe).

    무료 티어는 **증권사별 개별 의견·목표가를 주지 않는다**(``/stock/price-target`` 는 403 프리미엄).
    집계 5분류 카운트만 있으므로 국장 컨센서스(증권사별 목표가 원장)보다 밀도가 낮다 — 소비 표면은
    그 사실을 라벨로 정직 표기한다.
    """

    period: str            # YYYY-MM-DD (집계 월)
    strong_buy: int
    buy: int
    hold: int
    sell: int
    strong_sell: int


def _finite_pos(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if math.isfinite(f) and f > 0 else None


def _finite(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if math.isfinite(f) else None


def parse_quote(symbol: str, label: str, payload: Any) -> UsQuote | None:
    """``/quote`` 응답 → UsQuote. 필수(c·pc 유한 양수·dp 유한) 결측 → None(fail-soft).

    Finnhub 는 미지 심볼에 전부 0 인 응답을 주므로(에러 아님) c/pc>0 검증이 미지-심볼 가드를 겸한다.
    """
    if not isinstance(payload, dict):
        return None
    current = _finite_pos(payload.get("c"))
    prev = _finite_pos(payload.get("pc"))
    pct = _finite(payload.get("dp"))
    if current is None or prev is None or pct is None:
        return None
    ts = payload.get("t")
    return UsQuote(
        symbol=symbol,
        label=label,
        current=current,
        prev_close=prev,
        change_pct=pct,
        day_open=_finite_pos(payload.get("o")),
        day_high=_finite_pos(payload.get("h")),
        day_low=_finite_pos(payload.get("l")),
        ts_epoch=int(ts) if isinstance(ts, (int, float)) and ts > 0 else None,
    )


def parse_news(payload: Any, *, limit: int = 20) -> list[UsNewsItem]:
    """``/news`` 응답(list) → 헤드라인 목록. 손상 행은 건너뜀(fail-soft·부분 성공 허용)."""
    if not isinstance(payload, list):
        return []
    out: list[UsNewsItem] = []
    for row in payload:
        if not isinstance(row, dict):
            continue
        headline = str(row.get("headline") or "").strip()
        ts = row.get("datetime")
        if not headline or not isinstance(ts, (int, float)) or ts <= 0:
            continue
        out.append(
            UsNewsItem(
                headline=headline,
                source=str(row.get("source") or "").strip(),
                ts_epoch=int(ts),
                url=str(row.get("url") or "").strip(),
                summary=str(row.get("summary") or "").strip(),
            )
        )
        if len(out) >= limit:
            break
    return out


def _nonneg_int(v: Any) -> int:
    """카운트 필드 → 0 이상 정수(결측/음수/비수치 = 0). 애널리스트 카운트는 음수가 없다."""
    try:
        n = int(v)
    except (TypeError, ValueError):
        return 0
    return n if n >= 0 else 0


def parse_basic_financials(symbol: str, payload: Any) -> UsBasicFinancials | None:
    """``/stock/metric?metric=all`` → 밸류 비율 + 연간 스냅샷. metric dict 부재 → None(fail-soft).

    ``series.annual`` 은 지표별 시계열 목록이라 **period 로 조인**해 회계연도 행을 만든다(eps 가
    있는 연도만 채택 — 비어 있는 유령 연도 방지). 최신 회계연도부터 최대 ``_ANNUAL_MAX_YEARS`` 개.
    """
    if not isinstance(payload, dict):
        return None
    metric = payload.get("metric")
    if not isinstance(metric, dict):
        return None
    annual_rows: dict[str, dict[str, float | None]] = {}
    series = payload.get("series")
    annual_series = series.get("annual") if isinstance(series, dict) else None
    if isinstance(annual_series, dict):
        for key, contract_field in (("eps", "eps"), ("roa", "roa"), ("grossMargin", "gross_margin")):
            rows = annual_series.get(key)
            if not isinstance(rows, list):
                continue
            for row in rows:
                if not isinstance(row, dict):
                    continue
                period = str(row.get("period") or "").strip()
                if len(period) < 4 or not period[:4].isdigit():
                    continue
                annual_rows.setdefault(period, {})[contract_field] = _finite(row.get("v"))
    annual: list[UsAnnualFinancial] = []
    for period in sorted(annual_rows, reverse=True):
        fields = annual_rows[period]
        if fields.get("eps") is None:  # eps 없는 연도는 스냅샷 근거가 없으니 버린다
            continue
        annual.append(UsAnnualFinancial(
            fiscal_year=int(period[:4]),
            period_end=period,
            eps=fields.get("eps"),
            roa=fields.get("roa"),
            gross_margin=fields.get("gross_margin"),
        ))
        if len(annual) >= _ANNUAL_MAX_YEARS:
            break
    return UsBasicFinancials(
        symbol=symbol,
        pe_ttm=_finite(metric.get("peTTM")),
        pe_annual=_finite(metric.get("peAnnual")),
        pb_annual=_finite_pos(metric.get("pbAnnual")),
        eps_ttm=_finite(metric.get("epsTTM")),
        eps_annual=_finite(metric.get("epsAnnual")),
        market_cap_musd=_finite_pos(metric.get("marketCapitalization")),
        week52_high=_finite_pos(metric.get("52WeekHigh")),
        week52_low=_finite_pos(metric.get("52WeekLow")),
        annual=tuple(annual),
    )


def parse_company_profile(symbol: str, payload: Any) -> UsCompanyProfile | None:
    """``/stock/profile2`` → 회사 메타. 이름 결측(미지 심볼은 빈 dict) → None(fail-soft)."""
    if not isinstance(payload, dict):
        return None
    name = str(payload.get("name") or "").strip()
    if not name:
        return None
    return UsCompanyProfile(
        symbol=symbol,
        name=name,
        exchange=str(payload.get("exchange") or "").strip(),
        industry=str(payload.get("finnhubIndustry") or "").strip(),
        market_cap_musd=_finite_pos(payload.get("marketCapitalization")),
        weburl=str(payload.get("weburl") or "").strip(),
        ipo=str(payload.get("ipo") or "").strip(),
        country=str(payload.get("country") or "").strip(),
        currency=str(payload.get("currency") or "").strip(),
        share_outstanding=_finite_pos(payload.get("shareOutstanding")),
    )


def parse_recommendation_trends(payload: Any, *, limit: int = 6) -> list[UsRecommendation]:
    """``/stock/recommendation`` → 집계 카운트 목록(최신 월부터). 손상 행 skip(fail-soft)."""
    if not isinstance(payload, list):
        return []
    rows: list[UsRecommendation] = []
    for row in payload:
        if not isinstance(row, dict):
            continue
        period = str(row.get("period") or "").strip()
        if len(period) < 7 or not period[:4].isdigit():
            continue
        rows.append(UsRecommendation(
            period=period,
            strong_buy=_nonneg_int(row.get("strongBuy")),
            buy=_nonneg_int(row.get("buy")),
            hold=_nonneg_int(row.get("hold")),
            sell=_nonneg_int(row.get("sell")),
            strong_sell=_nonneg_int(row.get("strongSell")),
        ))
    rows.sort(key=lambda r: r.period, reverse=True)  # NEWEST-FIRST
    return rows[:limit]


# fetch 주입 시그니처: (path, params) -> parsed JSON. 기본 = httpx GET(토큰은 params 로).
FetchFn = Callable[[str, dict[str, str]], Any]


# Finnhub 공개 한도: 무료 60콜/분 + 전 플랜 30콜/초(키 단위). 한 분석의 loader 들이 동시에 부르므로
# 프로세스 안에서 한 한도를 나눠 쓴다(다른 프로세스와는 합산되지 않는다 — 한 프로세스 경계).
_RATE_WINDOWS: tuple[tuple[int, float], ...] = ((30, 1.0), (60, 60.0))
_HTTP_LOCK = threading.Lock()
_HTTP: httpx.Client | None = None


def _shared_http() -> httpx.Client:
    """Keep-alive pool for the process (a new client per call rebuilt the TLS context and
    reconnected each time — measured 2026-09-28: ~0.3 s context + a handshake per call)."""
    global _HTTP
    with _HTTP_LOCK:
        if _HTTP is None:
            _HTTP = httpx.Client(timeout=_TIMEOUT_SEC)
        return _HTTP


def _default_fetch(api_key: str) -> FetchFn:
    limiter = shared_window("finnhub", _RATE_WINDOWS)

    def fetch(path: str, params: dict[str, str]) -> Any:
        limiter.acquire()
        resp = _shared_http().get(f"{_BASE_URL}{path}", params={**params, "token": api_key})
        resp.raise_for_status()
        return resp.json()

    return fetch


class FinnhubClient:
    """read-only Finnhub — 국장 아침 컨텍스트(ETF 3종) + 시장 뉴스. 주문 능력 0(데이터 전용 키)."""

    def __init__(self, api_key: str, *, fetch_fn: FetchFn | None = None) -> None:
        if not api_key or not api_key.strip():
            raise ValueError("FinnhubClient: api_key must be non-empty (FINNHUB_API_KEY)")
        self._fetch: FetchFn = fetch_fn if fetch_fn is not None else _default_fetch(api_key.strip())

    def fetch_quote(self, symbol: str, label: str | None = None) -> UsQuote | None:
        """1심볼 quote. 실패/미지 심볼 → None + warning(fail-soft)."""
        try:
            payload = self._fetch("/quote", {"symbol": symbol})
        except Exception as exc:  # fail-soft: 컨텍스트 축 결측이 브리핑/스캔을 죽이지 않음
            logger.warning("finnhub quote fetch failed for %s: %s", symbol, exc)
            return None
        return parse_quote(symbol, label or symbol, payload)

    def fetch_us_market_snapshot(self) -> list[UsQuote]:
        """미장 컨텍스트 3종(SPY/DIA/QQQ) — 부분 성공 허용(실패 심볼은 결측)."""
        out: list[UsQuote] = []
        for symbol, label in US_INDEX_PROXIES:
            q = self.fetch_quote(symbol, label)
            if q is not None:
                out.append(q)
        return out

    def fetch_us_sector_snapshot(self) -> list[UsQuote]:
        """섹터 ETF 11종 등락(owner 2026-07-19 섹터 로테이션) — 부분 성공 허용(실패 심볼 결측)."""
        out: list[UsQuote] = []
        for symbol, label in US_SECTOR_ETFS:
            q = self.fetch_quote(symbol, label)
            if q is not None:
                out.append(q)
        return out

    def fetch_earnings_calendar(
        self, *, from_date: str, to_date: str, symbol: str | None = None,
        limit: int = 40, raise_on_error: bool = False,
    ) -> list[dict]:
        """미장 실적 캘린더. 시장 브리핑은 fail-soft, PIT 분석은 strict를 선택한다.

        반환 행 = {date, symbol, hour(amc/bmo/dmh), quarter, year,
        eps_estimate, revenue_estimate}(화이트리스트).
        hour 가 "오늘 밤 발표 → 내일 국장 갭" 컨텍스트의 핵심 축. 날짜 = YYYY-MM-DD.
        """
        try:
            params = {"from": from_date, "to": to_date}
            if symbol:
                params["symbol"] = symbol.strip().upper()
            payload = self._fetch("/calendar/earnings", params)
        except Exception as exc:
            logger.warning("finnhub earnings calendar fetch failed: %s", exc)
            if raise_on_error:
                raise
            return []
        rows = payload.get("earningsCalendar") if isinstance(payload, dict) else None
        if not isinstance(rows, list):
            if raise_on_error:
                raise ValueError("Finnhub earnings calendar response has no row array")
            return []
        out: list[dict] = []
        malformed_count = 0
        for r in rows:
            if not isinstance(r, dict):
                malformed_count += 1
                continue
            date = str(r.get("date") or "").strip()
            symbol = str(r.get("symbol") or "").strip()
            if not date or not symbol:
                malformed_count += 1
                continue
            out.append({
                "date": date, "symbol": symbol,
                "hour": str(r.get("hour") or "").strip() or None,
                # 예정 EPS를 전년 **동일 회계분기** 실제값과만 비교하기 위한 신원. 날짜 ±1년
                # 근접 매칭은 결산월 변경·53주 회계연도에서 다른 분기를 붙일 수 있어 금지한다.
                "quarter": (
                    r.get("quarter")
                    if isinstance(r.get("quarter"), int)
                    and not isinstance(r.get("quarter"), bool)
                    and 1 <= r["quarter"] <= 4 else None
                ),
                "year": (
                    r.get("year")
                    if isinstance(r.get("year"), int)
                    and not isinstance(r.get("year"), bool) else None
                ),
                "eps_estimate": _finite(r.get("epsEstimate")),
                "revenue_estimate": _finite(r.get("revenueEstimate")),
            })
            if len(out) >= limit:
                break
        if raise_on_error and malformed_count:
            raise ValueError(
                f"Finnhub earnings calendar contained {malformed_count} malformed rows"
            )
        return out

    def fetch_earnings_history(
        self, *, symbol: str, from_date: str, to_date: str, limit: int = 12,
        raise_on_error: bool = False,
    ) -> list[dict]:
        """Past dated earnings events with actual/estimate values for reaction analysis.

        ``period`` from the separate company-earnings endpoint is a fiscal-period end, not an
        announcement date.  Reactions therefore use the calendar endpoint's explicit ``date``.
        """
        try:
            payload = self._fetch(
                "/calendar/earnings",
                {"from": from_date, "to": to_date, "symbol": symbol.strip().upper()},
            )
        except Exception as exc:
            logger.warning("finnhub earnings history fetch failed for %s: %s", symbol, exc)
            if raise_on_error:
                raise
            return []
        rows = payload.get("earningsCalendar") if isinstance(payload, dict) else None
        if not isinstance(rows, list):
            if raise_on_error:
                raise ValueError("Finnhub earnings history response has no row array")
            return []
        out: list[dict] = []
        malformed = 0
        for row in rows:
            if not isinstance(row, dict):
                malformed += 1
                continue
            event_date = str(row.get("date") or "").strip()
            event_symbol = str(row.get("symbol") or "").strip().upper()
            if not event_date or event_symbol != symbol.strip().upper():
                malformed += 1
                continue
            out.append({
                "date": event_date,
                "symbol": event_symbol,
                "hour": str(row.get("hour") or "").strip().lower() or None,
                "quarter": row.get("quarter") if isinstance(row.get("quarter"), int) else None,
                "year": row.get("year") if isinstance(row.get("year"), int) else None,
                "eps_actual": _finite(row.get("epsActual")),
                "eps_estimate": _finite(row.get("epsEstimate")),
                "revenue_actual": _finite(row.get("revenueActual")),
                "revenue_estimate": _finite(row.get("revenueEstimate")),
            })
        if raise_on_error and malformed:
            raise ValueError(f"Finnhub earnings history contained {malformed} malformed rows")
        out.sort(key=lambda row: str(row["date"]), reverse=True)
        return out[:limit]

    def fetch_company_earnings(
        self,
        *,
        symbol: str,
        limit: int = 12,
        raise_on_error: bool = False,
    ) -> list[dict]:
        """회계분기 EPS actual/estimate 이력(``/stock/earnings``).

        이 엔드포인트의 ``period``는 발표일이 아니라 회계기간 종료일이다. 따라서 가격 반응일에는
        쓰지 않고, 예정 실적의 ``quarter/year``와 전년 동일 회계분기를 exact join하는 용도로만 쓴다.
        """
        normalized = symbol.strip().upper()
        try:
            payload = self._fetch(
                "/stock/earnings", {"symbol": normalized, "limit": max(1, limit)}
            )
        except Exception as exc:
            logger.warning("finnhub company earnings fetch failed for %s: %s", normalized, exc)
            if raise_on_error:
                raise
            return []
        if not isinstance(payload, list):
            if raise_on_error:
                raise ValueError("Finnhub company earnings response is not an array")
            return []
        out: list[dict] = []
        malformed = 0
        for row in payload:
            if not isinstance(row, dict):
                malformed += 1
                continue
            event_symbol = str(row.get("symbol") or "").strip().upper()
            period = str(row.get("period") or "").strip()
            quarter = row.get("quarter")
            fiscal_year = row.get("year")
            if (
                event_symbol != normalized
                or not period
                or not isinstance(quarter, int)
                or isinstance(quarter, bool)
                or not 1 <= quarter <= 4
                or not isinstance(fiscal_year, int)
                or isinstance(fiscal_year, bool)
            ):
                malformed += 1
                continue
            out.append({
                "symbol": event_symbol,
                "period": period,
                "quarter": quarter,
                "year": fiscal_year,
                "eps_actual": _finite(row.get("actual")),
                "eps_estimate": _finite(row.get("estimate")),
                "surprise": _finite(row.get("surprise")),
                "surprise_pct": _finite(row.get("surprisePercent")),
            })
        if raise_on_error and malformed:
            raise ValueError(f"Finnhub company earnings contained {malformed} malformed rows")
        return out[: max(0, limit)]

    def fetch_market_news(self, *, category: str = "general", limit: int = 20) -> list[UsNewsItem]:
        """시장 전체 뉴스 헤드라인(무료·매크로 촉매 원천). 실패 → [](fail-soft)."""
        try:
            payload = self._fetch("/news", {"category": category})
        except Exception as exc:
            logger.warning("finnhub news fetch failed (%s): %s", category, exc)
            return []
        return parse_news(payload, limit=limit)

    def fetch_basic_financials(self, symbol: str) -> UsBasicFinancials | None:
        """``/stock/metric?metric=all`` (무료·실측 2026-08-05). 실패/미지 심볼 → None(fail-soft)."""
        try:
            payload = self._fetch("/stock/metric", {"symbol": symbol, "metric": "all"})
        except Exception as exc:
            logger.warning("finnhub basic_financials fetch failed for %s: %s", symbol, exc)
            return None
        return parse_basic_financials(symbol, payload)

    def fetch_company_profile(self, symbol: str) -> UsCompanyProfile | None:
        """``/stock/profile2`` (무료·실측 2026-08-05). 실패/미지 심볼 → None(fail-soft)."""
        try:
            payload = self._fetch("/stock/profile2", {"symbol": symbol})
        except Exception as exc:
            logger.warning("finnhub profile2 fetch failed for %s: %s", symbol, exc)
            return None
        return parse_company_profile(symbol, payload)

    def fetch_company_news(
        self, symbol: str, *, from_date: str, to_date: str, limit: int = 20,
    ) -> list[UsNewsItem]:
        """``/company-news?symbol=&from=&to=`` (무료·실측 2026-08-05). 실패 → [](fail-soft).

        응답 형상은 시장 뉴스(``/news``)와 같아 :func:`parse_news` 를 공유한다. 날짜 = YYYY-MM-DD.
        """
        try:
            payload = self._fetch(
                "/company-news", {"symbol": symbol, "from": from_date, "to": to_date}
            )
        except Exception as exc:
            logger.warning("finnhub company_news fetch failed for %s: %s", symbol, exc)
            return []
        return parse_news(payload, limit=limit)

    def fetch_recommendation_trends(self, symbol: str) -> list[UsRecommendation]:
        """``/stock/recommendation`` 집계 카운트(무료·실측 2026-08-05). 실패 → [](fail-soft).

        ⚠️ ``/stock/price-target`` 는 무료 티어 403(프리미엄·실측) — 목표가 축은 UNSUPPORTED.
        """
        try:
            payload = self._fetch("/stock/recommendation", {"symbol": symbol})
        except Exception as exc:
            logger.warning("finnhub recommendation fetch failed for %s: %s", symbol, exc)
            return []
        return parse_recommendation_trends(payload)


__all__ = [
    "US_INDEX_PROXIES",
    "US_SECTOR_ETFS",
    "FinnhubClient",
    "UsAnnualFinancial",
    "UsBasicFinancials",
    "UsCompanyProfile",
    "UsNewsItem",
    "UsQuote",
    "UsRecommendation",
    "parse_basic_financials",
    "parse_company_profile",
    "parse_news",
    "parse_quote",
    "parse_recommendation_trends",
]
