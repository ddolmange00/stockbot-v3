"""DART OpenAPI 읽기 클라이언트 — 공시 목록(`list.json`)과 공시 세부 API 들의 공통 전송.

* 키는 호출자가 넘긴 값만 쓴다(환경변수 이름은 job 이 고른다). 키는 URL 쿼리에만 실리고,
  오류 문구·계보·로그에는 싣지 않는다(httpx 예외 문구에 URL 이 들어가므로 전송 예외는 문구를 버린다).
* 응답 ``status``: ``000`` = 정상, ``013`` = 조회 결과 없음(빈 목록 — 오류가 아니다), 그 밖 = 실패
  (``020`` 사용 한도 초과 포함). 실패 문구는 ``status`` 만 — 원문 ``message`` 를 옮기지 않는다.
* 호출 간 최소 간격(기본 0.12초) — DART 분당 한도 아래로 한 프로세스가 머문다.
* 날짜만 주는 원천이다(``rcept_dt``). 시각을 지어내지 않는다 — 쓰는 쪽이 제출일로 다룬다.
"""

from __future__ import annotations

import hashlib
import io
import re
import time
import zipfile
from collections.abc import Callable, Mapping
from datetime import date
from typing import Any

import httpx

from ..base import CallBudget, ProviderError, payload_sha256

BASE_URL = "https://opendart.fss.or.kr/api/"
#: 공시 목록 한 쪽의 최대 행 수(DART 상한).
PAGE_COUNT = 100
#: 회사 지정 없는 목록 조회의 최대 기간(DART: 3개월) — 호출자가 나눠 부른다.
MAX_LIST_DAYS = 90
OK_STATUS = "000"
NO_DATA_STATUS = "013"
DEFAULT_MIN_INTERVAL_S = 0.12
#: DART 문서 뷰어 — 사람이 원문을 여는 주소(``rcept_no`` 하나로 정해진다).
VIEWER_URL = "https://dart.fss.or.kr/dsaf001/main.do?rcpNo={rcept_no}"


def viewer_url(rcept_no: str) -> str:
    return VIEWER_URL.format(rcept_no=rcept_no)


def yyyymmdd(day: date) -> str:
    return day.strftime("%Y%m%d")


def parse_dart_date(text: Any) -> str | None:
    """``YYYYMMDD`` · ``YYYY-MM-DD`` · ``YYYY.MM.DD`` → ISO 날짜. 그 밖(``-``·빈칸)은 None."""
    if not isinstance(text, str):
        return None
    digits = text.strip().replace("-", "").replace(".", "")
    if len(digits) != 8 or not digits.isdigit():
        return None
    try:
        return date(int(digits[:4]), int(digits[4:6]), int(digits[6:])).isoformat()
    except ValueError:
        return None


class DartClient:
    """DART GET 한 가지. 응답 본문과 그 sha256 을 돌려준다."""

    provider_id = "dart_openapi"

    def __init__(
        self,
        api_key: str,
        http: httpx.Client,
        *,
        now_ns: Callable[[], int] = time.time_ns,
        sleep: Callable[[float], None] = time.sleep,
        monotonic: Callable[[], float] = time.monotonic,
        min_interval_s: float = DEFAULT_MIN_INTERVAL_S,
        budget: CallBudget | None = None,
    ) -> None:
        if not api_key:
            raise ProviderError("DART API key is missing")
        #: 모든 호출(목록 쪽·세부)이 먼저 가져가는 예산 — 없으면 무제한(일상 수집은 세부만 provider 가 센다).
        #: 과거 백필은 일 한도 원장(`stockbot_io.backfill_ledger.LedgerBudget`)을 넣는다.
        self.budget = budget
        self._api_key = api_key
        self._http = http
        self._now_ns = now_ns
        self._sleep = sleep
        self._monotonic = monotonic
        self._min_interval_s = min_interval_s
        self._last: float | None = None
        #: 이번 실행이 부른 횟수(로그용).
        self.calls = 0

    def _pace(self) -> None:
        if self._last is not None:
            wait = self._min_interval_s - (self._monotonic() - self._last)
            if wait > 0:
                self._sleep(wait)
        self._last = self._monotonic()

    def get(self, endpoint: str, params: Mapping[str, str]) -> tuple[dict[str, Any], str, int]:
        """``(본문, sha256, 수신 시각 ns)``. ``013`` 은 ``list`` 가 빈 본문으로 돌려준다."""
        if self.budget is not None and not self.budget.take():
            raise ProviderError(f"DART {endpoint}: 호출 예산 {self.budget.limit}회 소진")
        self._pace()
        self.calls += 1
        try:
            response = self._http.get(
                BASE_URL + endpoint,
                params={**params, "crtfc_key": self._api_key},
                timeout=30.0,
            )
        except httpx.HTTPError:
            raise ProviderError(f"DART {endpoint}: transport failed") from None
        received = int(self._now_ns())
        if response.status_code != 200:
            raise ProviderError(f"DART {endpoint}: HTTP {response.status_code}")
        try:
            body = response.json()
        except ValueError:
            raise ProviderError(f"DART {endpoint}: invalid JSON") from None
        if not isinstance(body, dict):
            raise ProviderError(f"DART {endpoint}: body is not an object")
        status = body.get("status")
        if status == NO_DATA_STATUS:
            body = {**body, "list": []}
        elif status != OK_STATUS:
            raise ProviderError(f"DART {endpoint}: status {status!r}")
        rows = body.get("list", [])
        if not isinstance(rows, list) or any(not isinstance(row, dict) for row in rows):
            raise ProviderError(f"DART {endpoint}: list is not a list of objects")
        return body, payload_sha256(body), received

    def get_document(self, rcept_no: str) -> tuple[dict[str, str], str, int]:
        """공시서류 원본(``document.xml``) — ``({파일 이름: 본문}, sha256, 수신 시각 ns)``.

        응답은 ZIP(공시 문서 XML 들)이고, 오류면 ZIP 이 아니라 ``<status>`` 를 담은 XML 이다(그 ``status`` 만 옮긴다).
        본문은 UTF-8, 안 되면 CP949 로 읽는다. sha256 = 받은 바이트 그대로의 것(계보)."""
        if self.budget is not None and not self.budget.take():
            raise ProviderError(f"DART document.xml: 호출 예산 {self.budget.limit}회 소진")
        self._pace()
        self.calls += 1
        try:
            response = self._http.get(
                BASE_URL + "document.xml",
                params={"rcept_no": rcept_no, "crtfc_key": self._api_key},
                timeout=60.0,
            )
        except httpx.HTTPError:
            raise ProviderError("DART document.xml: transport failed") from None
        received = int(self._now_ns())
        if response.status_code != 200:
            raise ProviderError(f"DART document.xml: HTTP {response.status_code}")
        content = response.content
        sha = hashlib.sha256(content).hexdigest()
        if not zipfile.is_zipfile(io.BytesIO(content)):
            status = re.search(rb"<status>\s*([0-9]+)\s*</status>", content)
            raise ProviderError(
                f"DART document.xml: status {status.group(1).decode() if status else '?'!r}"
            )
        files: dict[str, str] = {}
        with zipfile.ZipFile(io.BytesIO(content)) as archive:
            for name in sorted(archive.namelist()):
                data = archive.read(name)
                try:
                    files[name] = data.decode("utf-8")
                except UnicodeDecodeError:
                    files[name] = data.decode("cp949", errors="replace")
        return files, sha, received

    def list_filings(
        self, start: date, end: date, pblntf_ty: str
    ) -> tuple[list[dict[str, Any]], list[str]]:
        """``[start, end]`` 의 공시 목록(한 공시 유형, 모든 회사) — 쪽을 끝까지 넘긴다.

        기간은 :data:`MAX_LIST_DAYS` 이하여야 한다(호출자가 나눈다). 돌려주는 계보 = 쪽마다 sha256.
        """
        if end < start:
            raise ValueError("end precedes start")
        if (end - start).days > MAX_LIST_DAYS:
            raise ValueError(f"a DART list window is at most {MAX_LIST_DAYS} days")
        rows: list[dict[str, Any]] = []
        revisions: list[str] = []
        page = 1
        while True:
            body, sha, _ = self.get(
                "list.json",
                {
                    "bgn_de": yyyymmdd(start),
                    "end_de": yyyymmdd(end),
                    "pblntf_ty": pblntf_ty,
                    "page_no": str(page),
                    "page_count": str(PAGE_COUNT),
                },
            )
            revisions.append(
                f"dart:list:{pblntf_ty}:{yyyymmdd(start)}-{yyyymmdd(end)}:{page}:{sha}"
            )
            rows.extend(body.get("list", []))
            total_page = body.get("total_page")
            try:
                total = int(total_page) if total_page is not None else 1
            except (TypeError, ValueError):
                raise ProviderError("DART list.json: total_page is not an integer") from None
            if page >= total or not body.get("list"):
                break
            page += 1
        return rows, revisions


__all__ = [
    "BASE_URL",
    "MAX_LIST_DAYS",
    "PAGE_COUNT",
    "DartClient",
    "parse_dart_date",
    "viewer_url",
    "yyyymmdd",
]
