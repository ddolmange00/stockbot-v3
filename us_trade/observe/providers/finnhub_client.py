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
  - 무료 60콜/분 대비 국장 사용량은 자릿수 아래(아침 3콜 + 뉴스 수콜) — 자체 스로틀 불요.
    미장 트레이딩 확장 시(다종목 폴) rate limiter 를 그때 단다(§7-6 지금 불필요한 구조 금지).
"""
from __future__ import annotations

import logging
import math
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import httpx

logger = logging.getLogger(__name__)

_BASE_URL = "https://finnhub.io/api/v1"
_TIMEOUT_SEC = 10.0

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
    """Finnhub ``/news`` 1건 — 헤드라인만(감성 라벨 없음·해석은 소비자)."""

    headline: str
    source: str
    ts_epoch: int
    url: str
    summary: str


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


# fetch 주입 시그니처: (path, params) -> parsed JSON. 기본 = httpx GET(토큰은 params 로).
FetchFn = Callable[[str, dict[str, str]], Any]


def _default_fetch(api_key: str) -> FetchFn:
    def fetch(path: str, params: dict[str, str]) -> Any:
        resp = httpx.get(
            f"{_BASE_URL}{path}", params={**params, "token": api_key}, timeout=_TIMEOUT_SEC
        )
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
        self, *, from_date: str, to_date: str, limit: int = 40,
    ) -> list[dict]:
        """미장 실적 캘린더(무료 티어 — OpenAPI spec freeTier 명시·조사 2026-07-19). 실패 = [](fail-soft).

        반환 행 = {date, symbol, hour(amc/bmo/dmh), eps_estimate, revenue_estimate}(화이트리스트).
        hour 가 "오늘 밤 발표 → 내일 국장 갭" 컨텍스트의 핵심 축. 날짜 = YYYY-MM-DD.
        """
        try:
            payload = self._fetch("/calendar/earnings", {"from": from_date, "to": to_date})
        except Exception as exc:
            logger.warning("finnhub earnings calendar fetch failed: %s", exc)
            return []
        rows = payload.get("earningsCalendar") if isinstance(payload, dict) else None
        if not isinstance(rows, list):
            return []
        out: list[dict] = []
        for r in rows:
            if not isinstance(r, dict):
                continue
            date = str(r.get("date") or "").strip()
            symbol = str(r.get("symbol") or "").strip()
            if not date or not symbol:
                continue
            out.append({
                "date": date, "symbol": symbol,
                "hour": str(r.get("hour") or "").strip() or None,
                "eps_estimate": _finite(r.get("epsEstimate")),
                "revenue_estimate": _finite(r.get("revenueEstimate")),
            })
            if len(out) >= limit:
                break
        return out

    def fetch_market_news(self, *, category: str = "general", limit: int = 20) -> list[UsNewsItem]:
        """시장 전체 뉴스 헤드라인(무료·매크로 촉매 원천). 실패 → [](fail-soft)."""
        try:
            payload = self._fetch("/news", {"category": category})
        except Exception as exc:
            logger.warning("finnhub news fetch failed (%s): %s", category, exc)
            return []
        return parse_news(payload, limit=limit)


__all__ = [
    "US_INDEX_PROXIES",
    "US_SECTOR_ETFS",
    "FinnhubClient",
    "UsNewsItem",
    "UsQuote",
    "parse_news",
    "parse_quote",
]
