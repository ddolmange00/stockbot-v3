"""Naver News Search API → NewsArticleRow 어댑터.

엔드포인트: GET https://openapi.naver.com/v1/search/news.json
  query=<종목명 or 티커>&display=100&sort=date
헤더: X-Naver-Client-Id / X-Naver-Client-Secret (env/naver.env 또는 discord.env)

probe 확정(2026-06-02, 삼성전자 005930):
  - top-level keys: lastBuildDate / total / start / display / items
  - items[].keys: title / originallink / link / description / pubDate
  - pubDate 형식: RFC 2822 + KST (+0900) — e.g. "Tue, 02 Jun 2026 22:16:00 +0900"
  - 대형주 display=100 포화 시 ~6h 치 기사, latency <1분(실시간).
  - 무료 25k/일(검색계열 공통).

약관(NAVER API 서비스 이용약관 2026-10-07 개정, 검색 API 2.3·2.4 — docs/research/
2026-10-18-source-terms-addendum.md K1): 검색 결과와 그 가공·파생물은 서버에 **최대 21일**만
임시 보관하고 기간이 지나면 지체 없이 삭제한다 · AI 입력·학습·평가·노출 금지 · 제3자 제공 금지.
그래서 이 어댑터는 검색 결과(제목·요약·링크)를 로그에 남기지 않고(건수·우리 키워드만), 보관하는
캐시는 :data:`NAVER_SEARCH_RETENTION` 이 지나면 지운다(``refresh_desk_market_data`` 관심종목 뉴스 ·
``scripts/ops/k1_purge_files.py`` 저장분 정리).
"""
from __future__ import annotations

import logging
from collections.abc import Callable, Sequence
from datetime import timedelta
from email.utils import parsedate_to_datetime
from typing import Any

from stockbot.strategies.signals.event.news_velocity import (
    RELEVANCE_DESC_FINANCIAL,
    RELEVANCE_DROP_ENUMERATION,
    NewsArticleRow,
    explain_relevance,
)

log = logging.getLogger(__name__)

_NEWS_URL = "https://openapi.naver.com/v1/search/news.json"

#: 검색 API 2.4 "서버 보관: 이력 조회 목적으로 최대 21일" — 저장 시각부터 센다(발행 시각 아님).
NAVER_SEARCH_RETENTION = timedelta(days=21)
NAVER_SEARCH_RETENTION_DAYS = 21
#: 보관 기한이 지나 지운 자리에 남기는 사유(화면·영수증 공용 문장).
NAVER_RETENTION_REASON = "네이버 검색 API 약관 2.4 — 서버 보관 21일이 지나 저장분을 지웠습니다"

# fetch_fn seam 타입(테스트 격리). (url, params, headers) → raw JSON dict.
FetchFn = Callable[[str, dict[str, Any], dict[str, str]], dict[str, Any]]


class NaverNewsParseError(Exception):
    ...


class NaverNewsError(Exception):
    """HTTP 오류 or 예상치 못한 응답 구조."""
    ...


def parse_news_articles(items: list[dict[str, Any]]) -> list[NewsArticleRow]:
    """Naver News API items → NewsArticleRow 목록(입력 순서 보존=newest-first).

    깨진 행(pubDate 부재·파싱불가) → skip + log.warning.
    kis_daily_records 동형 honest-skip 계약.
    빈 items → [].
    """
    result: list[NewsArticleRow] = []
    for i, item in enumerate(items):
        raw_date = item.get("pubDate", "")
        if not raw_date:
            log.warning("naver_news: missing pubDate at index %d, skipping", i)
            continue
        try:
            dt = parsedate_to_datetime(raw_date)  # RFC 2822 → tz-aware datetime
        except Exception as exc:
            log.warning(
                "naver_news: unparseable pubDate %r at index %d: %s", raw_date, i, exc
            )
            continue
        if dt.tzinfo is None:
            log.warning(
                "naver_news: pubDate %r at index %d has no timezone, skipping", raw_date, i
            )
            continue
        # title 은 catalyst 유형 조분류(측정 채널)에 쓰인다 — 부재/비문자열이면 빈 문자열(honest,
        # classify_catalyst_type → None). Naver 표제엔 <b></b> 하이라이트 태그가 섞이나 tokenize_title
        # 이 영숫자/한글 런만 추출해 무해(별도 strip 불요).
        raw_title = item.get("title", "")
        title = raw_title if isinstance(raw_title, str) else ""
        # 원문 URL(originallink 우선·link 폴백) — 섹션 판별 실측 축(2026-07-18).
        raw_url = item.get("originallink") or item.get("link") or ""
        url = raw_url if isinstance(raw_url, str) else ""
        result.append(NewsArticleRow(pub_date=dt, title=title, url=url))
    return result


def fetch_naver_news(
    query: str,
    *,
    longer_listed_names: tuple[str, ...] = (),
    client_id: str,
    client_secret: str,
    display: int = 100,
    fetch_fn: Callable[[str, dict[str, Any], dict[str, str]], dict[str, Any]] | None = None,
) -> list[NewsArticleRow]:
    """Naver News 검색 → NewsArticleRow 목록(newest-first).

    fetch_fn(url, params, headers) → raw dict 주입(무네트워크 테스트).
    미주입 시 httpx 동기 클라이언트 1회 GET.

    NaverNewsError: HTTP 오류 / 응답 구조 이상.
    NaverNewsParseError: items 타입 이상.
    """
    params: dict[str, Any] = {
        "query": query,
        "display": min(max(1, display), 100),  # API 상한 100
        "sort": "date",
    }
    headers = {
        "X-Naver-Client-Id": client_id,
        "X-Naver-Client-Secret": client_secret,
    }

    if fetch_fn is not None:
        raw = fetch_fn(_NEWS_URL, params, headers)
    else:
        import httpx
        try:
            resp = httpx.get(_NEWS_URL, params=params, headers=headers, timeout=10.0)
            resp.raise_for_status()
            raw = resp.json()
        except httpx.HTTPStatusError as exc:
            raise NaverNewsError(f"Naver News HTTP {exc.response.status_code}") from exc
        except Exception as exc:
            raise NaverNewsError(f"Naver News request failed: {exc}") from exc

    items = raw.get("items", [])
    if not isinstance(items, list):
        raise NaverNewsParseError(f"items must be list, got {type(items).__name__}")
    # W2 후속(관련성 필터): 종목명(query)이 제목에 없고 description 부수 언급뿐인 기사(공유문구·
    # 시황 나열·검색 아티팩트)를 velocity/촉매 산입 전에 제외 — 실측 위양성(카카오←축구) 차단.
    # 판정 = is_relevant_article(위치 기반·순수). 필터 전/후 카운트 로그 = shadow 보정 관측축.
    # 비-dict item 은 필터를 통과시킨다(여기선 크래시만 방지) — parse_news_articles 가 .get() 에서
    # raise 하고 get_articles fail-soft 가 배치째 삼키는 기존 거동 유지(검수 정정: "skip" 아님·
    # 실 NAVER 는 dict 리스트라 실무 무의미·회귀 아님).
    kept: list[dict[str, Any]] = []
    desc_kw_hits: dict[str, int] = {}
    enum_dropped = 0
    for it in items:
        if not isinstance(it, dict):
            kept.append(it)  # parse 가 기존 계약대로 처리(위 주석)
            continue
        title = it.get("title") if isinstance(it.get("title"), str) else ""
        desc = it.get("description") if isinstance(it.get("description"), str) else ""
        ok, branch, kw = explain_relevance(
            query, title, desc, longer_names=longer_listed_names,
        )
        if branch == RELEVANCE_DROP_ENUMERATION:
            enum_dropped += 1  # 나열 시황 드롭 관측(튜닝 재평가 축)
        if ok:
            kept.append(it)
            # desc-only 통과 = 튜닝 대상 브랜치(quant MINOR 광의어 과대) — 발화한 **우리 키워드**의
            # 히스토그램만 남긴다. 기사 제목·링크 표본은 로그에 쓰지 않는다(약관 K1 — 검색 결과를
            # 로그 파일에 보관하면 21일 임시 보관 밖의 저장이 된다).
            if branch == RELEVANCE_DESC_FINANCIAL and kw:
                desc_kw_hits[kw] = desc_kw_hits.get(kw, 0) + 1
    if len(kept) != len(items):
        log.info(
            "naver_news relevance filter: %s kept %d/%d enum_dropped=%d desc_kw=%s",
            query, len(kept), len(items), enum_dropped, desc_kw_hits or None,
        )
    return parse_news_articles(kept)


class NaverNewsProvider:
    """NewsVelocityProvider 라이브 구현 — 티커→종목명→Naver News 검색.

    펀넬은 티커(005930)만 들고 다니나 Naver News는 종목명("삼성전자")으로 검색해야
    의미있는 결과가 나온다(티커 검색=거의 0건, 라이브 확인). 따라서 어댑터가 티커를
    종목명으로 변환(ticker_name_fn, 캐시) 후 검색.

    **fail-soft 계약**: 종목명 조회 실패·뉴스 fetch 실패(rate-limit/네트워크 transient)는
    예외를 삼키고 [] 반환 — 전체 스캔(candidate 생산)을 죽이지 않는다(high-recall 보호).
    빈 결과 → enrich_news가 velocity 0 → 태그 omit(data-honest). 즉 뉴스 장애가 랭킹·
    candidate에 영향 주지 않는다(family_scores 비움과 동일 격리 원칙).

    ⚠️ 종목명 검색은 노이즈를 포함할 수 있다(시황 기사에 언급된 대형주, 동명 회사 등).
    예측력은 reject_tracker forward verdict로 측정 — family_scores 비워 측정 전 랭킹 무영향.

    ticker_name_fn: 티커→종목명. **필수 주입**(RD-8.9) — 라이브 조립은 KIS 종목 마스터 캐시
        기반 lookup 을 넣는다(``live_providers.build_news_provider``). 미주입이면 이름 해소
        불가로 기사 0건(fail-soft) — 값을 지어내지 않는다.
    fetch_fn: fetch_naver_news로 위임(무네트워크 테스트).
    """

    def __init__(
        self,
        client_id: str,
        client_secret: str,
        *,
        display: int = 100,
        ticker_name_fn: Callable[[str], str] | None = None,
        fetch_fn: FetchFn | None = None,
    ) -> None:
        self._client_id = client_id
        self._client_secret = client_secret
        self._display = display
        self._ticker_name_fn = ticker_name_fn
        self._fetch_fn = fetch_fn
        self._name_cache: dict[str, str | None] = {}
        # 상장사명 사전(2026-07-18 계열사 보정) — 스캔 조립이 KRX 섹터 분류 부산물로 주입(추가 콜 0).
        # 빈 셋 = 사전 모드 미가동 → 필터는 조사 폴백(fail-soft).
        self._known_listed_names: frozenset[str] = frozenset()
        self._longer_cache: dict[str, tuple[str, ...]] = {}  # name→접두 확장(사전 10만 대비 캐시)

    def set_known_listed_names(self, names: frozenset[str] | set[str]) -> None:
        """실존 법인명 사전 주입(스캔 조립 1회) — 관련성 필터의 계열/자회사 판정(사전 모드).

        2026-07-18 확장: 상장사명(KRX 섹터 부산물)에 더해 **DART 전 법인명(비상장 자회사 포함)**
        합집합이 들어온다 — 확장 토큰이 어떤 실존 법인이든 그 회사 기사지 본체 기사가 아니다.
        """
        self._known_listed_names = frozenset(n for n in names if isinstance(n, str) and n)
        self._longer_cache.clear()

    def _resolve_name(self, symbol: str) -> str | None:
        """티커 → 종목명(캐시). 미주입·조회 실패·빈 결과 → None(캐시).

        조회 호출 전체를 try로 감싼다(fail-soft): 주입된 lookup 이 예외를 던져도 None 으로
        강등 — 스캔은 계속한다.
        """
        if symbol in self._name_cache:
            return self._name_cache[symbol]
        name: str | None
        fn = self._ticker_name_fn
        if fn is None:
            log.warning("naver_news: ticker_name_fn 미주입 — %s 뉴스 조회 omit", symbol)
            self._name_cache[symbol] = None
            return None
        try:
            raw = fn(symbol)
        except Exception as exc:
            log.warning("naver_news: ticker name lookup failed for %s: %s", symbol, exc)
            raw = None
        # isinstance를 truthiness보다 먼저: lookup 구현이 미존재 티커에 예외가 아니라 빈
        # DataFrame 같은 truthiness-ambiguous 객체를 돌려줄 수 있다(구 pykrx 실측) →
        # `not <DataFrame>`은 ambiguous ValueError. str이 아니면 즉시 None(빈 문자열 포함).
        if not isinstance(raw, str) or not raw:
            name = None
        else:
            name = raw
        self._name_cache[symbol] = name
        return name

    def get_articles(self, symbol: str) -> Sequence[NewsArticleRow]:
        """티커의 종목명으로 최근 뉴스 조회. 실패 시 [](fail-soft).

        뉴스 장애(rate-limit/네트워크/파서/예상외)는 스캔(candidate 생산)을 죽이면
        안 된다(high-recall 보호) → broad Exception을 삼키고 []. BaseException
        (KeyboardInterrupt/SystemExit)은 전파. 로그엔 symbol/name/exc만(키 미포함).
        """
        name = self._resolve_name(symbol)
        if not name:
            return []
        try:
            # 사전 모드: name 으로 시작하는 **타 법인명**(name 자신 제외)만 추려 전달 —
            # "카카오" → (카카오페이, 카카오모빌리티, …). 빈 튜플 = 조사 폴백.
            # 사전이 DART 합집합(10만+)이라 심볼당 결과를 캐시(스캔 65심볼 x 전수 순회 방지).
            longer = self._longer_cache.get(name)
            if longer is None:
                longer = tuple(
                    n for n in self._known_listed_names
                    if n != name and n.startswith(name)
                )
                self._longer_cache[name] = longer
            return fetch_naver_news(
                name,
                longer_listed_names=longer,
                client_id=self._client_id,
                client_secret=self._client_secret,
                display=self._display,
                fetch_fn=self._fetch_fn,
            )
        except Exception as exc:
            log.warning("naver_news: fetch failed for %s(%s): %s", symbol, name, exc)
            return []
