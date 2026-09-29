"""SEC EDGAR 읽기 클라이언트 — 회사 코드표 · 제출 목록 · 제출 문서.

* SEC 공정 이용 규칙: 모든 요청에 연락처가 있는 ``User-Agent`` — 환경변수 **이름**(기본
  ``SEC_USER_AGENT``)으로만 받는다. 초당 10건 한도 아래(기본 간격 0.12초).
* 키가 없는 공개 원천이라 계보는 응답 바이트의 sha256 이다.
"""

from __future__ import annotations

import json
import time
from collections.abc import Callable, Mapping
from typing import Any

import httpx

from ..base import ProviderError, payload_sha256

TICKERS_URL = "https://www.sec.gov/files/company_tickers.json"
SUBMISSIONS_URL = "https://data.sec.gov/submissions/CIK{cik:010d}.json"
ARCHIVE_URL = "https://www.sec.gov/Archives/edgar/data/{cik}/{folder}/{name}"
INDEX_URL = "https://www.sec.gov/Archives/edgar/data/{cik}/{folder}/{accession}-index.htm"
DEFAULT_MIN_INTERVAL_S = 0.12
#: Throttled answers asked again (429 Too Many Requests, 503 while SEC sheds load).
THROTTLE_STATUSES = (429, 503)
THROTTLE_RETRIES = 3
#: Longest wait honoured from a Retry-After header.
MAX_RETRY_AFTER_S = 60.0


def _retry_after(response: httpx.Response, attempt: int) -> float:
    """The server's Retry-After seconds (capped), else 1, 2, 4 s by attempt."""
    raw = response.headers.get("Retry-After", "")
    try:
        seconds = float(raw)
    except ValueError:
        seconds = 0.0
    if seconds > 0:
        return min(seconds, MAX_RETRY_AFTER_S)
    return float(2**attempt)


def folder_of(accession: str) -> str:
    return accession.replace("-", "")


def index_url(cik: int, accession: str) -> str:
    """사람이 여는 제출 색인 쪽."""
    return INDEX_URL.format(cik=cik, folder=folder_of(accession), accession=accession)


class SecClient:
    """GET 한 가지(JSON 또는 바이트)."""

    provider_id = "sec_edgar"

    def __init__(
        self,
        user_agent: str,
        http: httpx.Client,
        *,
        sleep: Callable[[float], None] = time.sleep,
        monotonic: Callable[[], float] = time.monotonic,
        min_interval_s: float = DEFAULT_MIN_INTERVAL_S,
    ) -> None:
        if not user_agent.strip() or "\n" in user_agent or "\r" in user_agent:
            raise ProviderError("SEC User-Agent is missing or invalid")
        self._headers = {"User-Agent": user_agent, "Accept-Encoding": "gzip, deflate"}
        self._http = http
        self._sleep = sleep
        self._monotonic = monotonic
        self._min_interval_s = min_interval_s
        self._last: float | None = None
        self.calls = 0

    def _pace(self) -> None:
        if self._last is not None:
            wait = self._min_interval_s - (self._monotonic() - self._last)
            if wait > 0:
                self._sleep(wait)
        self._last = self._monotonic()

    def get_bytes(self, url: str) -> bytes:
        for attempt in range(THROTTLE_RETRIES + 1):
            self._pace()
            self.calls += 1
            try:
                response = self._http.get(url, headers=self._headers, timeout=30.0)
            except httpx.HTTPError as exc:
                raise ProviderError(f"SEC transport failed ({type(exc).__name__})") from None
            if response.status_code in THROTTLE_STATUSES and attempt < THROTTLE_RETRIES:
                # SEC's limit is per host across every client on it (the semantic and document
                # jobs share it): wait as told, else back off, then ask again.
                self._sleep(_retry_after(response, attempt))
                continue
            if response.status_code != 200:
                raise ProviderError(f"SEC HTTP {response.status_code}")
            return response.content
        raise AssertionError("unreachable")

    def get_json(self, url: str) -> tuple[Any, str]:
        body = self.get_bytes(url)
        try:
            parsed = json.loads(body)
        except ValueError:
            raise ProviderError("SEC returned invalid JSON") from None
        return parsed, payload_sha256(parsed)

    def tickers(self) -> tuple[dict[str, tuple[int, str | None]], str]:
        """티커 → (CIK, 회사명) (``company_tickers.json``)."""
        body, sha = self.get_json(TICKERS_URL)
        if not isinstance(body, Mapping):
            raise ProviderError("SEC company_tickers.json is not an object")
        out: dict[str, tuple[int, str | None]] = {}
        for row in body.values():
            if not isinstance(row, Mapping):
                raise ProviderError("SEC company_tickers.json row is not an object")
            ticker, cik, title = row.get("ticker"), row.get("cik_str"), row.get("title")
            if isinstance(ticker, str) and isinstance(cik, int) and cik > 0:
                out[ticker.upper()] = (cik, title if isinstance(title, str) and title else None)
        if not out:
            raise ProviderError("SEC company_tickers.json holds no ticker")
        return out, sha

    def submissions(self, cik: int) -> tuple[list[dict[str, Any]], str]:
        """최근 제출 목록(``filings.recent`` 의 열 배열을 행으로)."""
        body, sha = self.get_json(SUBMISSIONS_URL.format(cik=cik))
        filings = body.get("filings") if isinstance(body, Mapping) else None
        recent = filings.get("recent") if isinstance(filings, Mapping) else None
        required = (
            "accessionNumber",
            "filingDate",
            "acceptanceDateTime",
            "form",
            "primaryDocument",
        )
        if not isinstance(recent, Mapping) or any(key not in recent for key in required):
            raise ProviderError("SEC submissions: filings.recent lacks required arrays")
        columns = {key: recent[key] for key in required}
        # 8-K 항목(``2.02`` 실적 발표 등) — 있으면 같이 싣는다.
        if isinstance(recent.get("items"), list):
            columns["items"] = recent["items"]
        if any(not isinstance(values, list) for values in columns.values()):
            raise ProviderError("SEC submissions: filings.recent fields are not arrays")
        size = len(columns["accessionNumber"])
        if any(len(values) != size for values in columns.values()):
            raise ProviderError("SEC submissions: filings.recent arrays differ in length")
        rows = [{key: values[i] for key, values in columns.items()} for i in range(size)]
        return rows, sha

    def document(self, cik: int, accession: str, name: str) -> bytes:
        return self.get_bytes(ARCHIVE_URL.format(cik=cik, folder=folder_of(accession), name=name))


__all__ = ["SecClient", "folder_of", "index_url"]
