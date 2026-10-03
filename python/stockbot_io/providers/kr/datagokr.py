"""공공데이터포털(data.go.kr) 게이트웨이 응답 읽기 — KOFIA 종합통계 · KSD 증권대차 수집기 공통(DAT-24 KR ④⑤).

* 키 = 포털 **서비스키 하나**(사용자 단위 — 서비스마다 활용신청이 승인돼야 그 서비스에 통한다). 환경변수 **이름**으로만
  받고(``--api-key-env``, 기본 ``DATA_GO_KR_API_KEY``), 포털이 주는 "인코딩" 형태(``%2B``…)면 한 번 풀어 디코딩 형태로
  통일한다(전송층이 다시 인코딩하므로 그대로 쓰면 ``%252B`` = 미등록 키로 튕긴다 — 레거시 `customs_trade.normalize_service_key`
  와 같은 규칙, 이 패키지는 ``stockbot`` 을 import 하지 않아 같은 두 줄을 여기 둔다).
* 응답: JSON(``resultType=json``)이면 ``response.header.resultCode``·``body.items.item``, XML 이면 같은 이름의 요소. 게이트웨이
  오류 봉투(``OpenAPI_ServiceResponse/cmmMsgHeader`` 의 ``returnAuthMsg``·``errMsg``)·``resultCode`` ≠ 00 은
  :class:`~stockbot_io.providers.base.ProviderError`(코드만 — 키는 문구에 없다). ``items`` 가 비면 빈 목록(그날 자료 없음)이고
  오류가 아니다 — 0 행을 정상 값으로 바꾸지 않고 호출자가 사유를 남긴다.
"""

from __future__ import annotations

import json
import re
import xml.etree.ElementTree as ET
from collections.abc import Mapping
from typing import Any
from urllib.parse import unquote

from ..base import ProviderError
from ..public_http import Fetched, PublicHttp, url_label

OK_CODES = frozenset({"00", "0", "000", "INFO-000"})
#: data.go.kr 표준 03 = NODATA_ERROR(조건에 맞는 행 없음 — 휴장일·미게시일). KSD 게이트웨이는 앞 0 없이 "3" 으로 준다.
#: 오류가 아니라 빈 결과다: 호출자가 "행 없음" 사유를 남긴다.
NODATA_CODES = frozenset({"03", "3", "NODATA_ERROR"})
#: 게이트웨이 오류 코드 → 행동할 수 있는 사유.
HINTS = {
    "SERVICE_KEY_IS_NOT_REGISTERED_ERROR": "서비스키 미등록 — 이 데이터셋의 활용신청 승인 전이거나 키 문자열이 다르다",
    "SERVICE_ACCESS_DENIED_ERROR": "서비스 접근 거부 — 활용신청 상태(승인·일시중지) 확인",
    "PERMISSION_DENIED": "권한 없음 — 활용신청 확인",
    "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR": "일일 트래픽 한도 초과",
    "NO_OPENAPI_SERVICE_ERROR": "오픈API 서비스 없음(경로 확인)",
}


def normalize_service_key(raw: str) -> str:
    token = raw.strip()
    return unquote(token) if re.search(r"%[0-9A-Fa-f]{2}", token) else token


def _local(tag: str) -> str:
    return tag.rpartition("}")[2]


def _xml_items(root: ET.Element) -> tuple[str | None, str | None, list[dict[str, str]], int | None]:
    code = message = None
    items: list[dict[str, str]] = []
    total = None
    for element in root.iter():
        name = _local(element.tag)
        text = (element.text or "").strip()
        if name in ("resultCode",) and code is None:
            code = text
        elif name in ("resultMsg",) and message is None:
            message = text
        elif name == "returnAuthMsg" and text:
            # 게이트웨이의 구체 코드(SERVICE_KEY_IS_NOT_REGISTERED_ERROR 등)가 일반 문구(errMsg)보다 우선.
            code, message = text, text
        elif name == "errMsg" and text and (code is None or code in OK_CODES):
            code, message = text, text
        elif name == "totalCount" and text.isdigit():
            total = int(text)
        elif name == "item":
            items.append({_local(child.tag): (child.text or "").strip() for child in element})
    return code, message, items, total


def parse(fetched: Fetched, where: str) -> tuple[list[dict[str, Any]], int | None]:
    """응답 → (item 목록, totalCount). 오류 봉투 = ProviderError."""
    body = fetched.body or b""
    text = body.decode("utf-8", errors="replace").strip()
    if text.startswith("{"):
        try:
            doc = json.loads(text, parse_float=str)
        except ValueError:
            raise ProviderError(f"{where}: JSON 해석 실패") from None
        response = doc.get("response", doc) if isinstance(doc, Mapping) else {}
        header = response.get("header", {}) if isinstance(response, Mapping) else {}
        code = str(
            header.get("resultCode", doc.get("resultCode", ""))
            if isinstance(header, Mapping)
            else ""
        )
        if code in NODATA_CODES:
            return [], 0
        if code and code not in OK_CODES:
            raise ProviderError(f"{where}: resultCode={code} {HINTS.get(code, '')}".strip())
        payload = response.get("body", {}) if isinstance(response, Mapping) else {}
        items = payload.get("items") if isinstance(payload, Mapping) else None
        if isinstance(items, Mapping):
            items = items.get("item")
        if isinstance(items, Mapping):
            items = [items]
        rows = [dict(i) for i in items or [] if isinstance(i, Mapping)]
        total = payload.get("totalCount") if isinstance(payload, Mapping) else None
        return rows, int(total) if str(total or "").isdigit() else None
    if text.startswith("<"):
        try:
            root = ET.fromstring(text)
        except ET.ParseError:
            raise ProviderError(f"{where}: XML 해석 실패") from None
        code, _message, items, total = _xml_items(root)
        if code in NODATA_CODES:
            return [], 0
        if code and code not in OK_CODES:
            raise ProviderError(f"{where}: {code} {HINTS.get(code, '')}".strip())
        return items, total
    raise ProviderError(f"{where}: JSON·XML 이 아닌 응답")


#: 서비스 경로 → 활용신청 데이터셋 번호(오류 문구가 무엇을 신청해야 하는지 말하게).
DATASETS = {
    "apis.data.go.kr/1160100/service/GetKofiaStatisticsInfoService": "15094809",
    "apis.data.go.kr/B552481/SlbSvc": "15157426",
}
#: 게이트웨이가 서비스키를 이 서비스에 통과시키지 않을 때의 상태(2026-10-03 첫 실행: 두 서비스 모두 활용신청 전 → 403).
DENIED = (401, 403)


class QuotaExhausted(ProviderError):
    """재시도(``Retry-After``·지수 대기) 뒤에도 HTTP 429 — 이 키의 그날 트래픽 한도가 찬 것으로 본다.

    2026-10-04 KSD 첫 정상 실행: 종목별 이력 99번째 뒤로 228종목이 전부 429 였고, 수집기는 종목마다 4번씩 다시
    불러 한도를 계속 태웠다. 호출자는 이걸 받으면 그 원천의 남은 호출을 멈추고 남은 수를 사유로 남긴다.
    """


def dataset_of(url: str) -> str | None:
    label = url_label(url)
    return next((number for prefix, number in DATASETS.items() if label.startswith(prefix)), None)


def call(
    http: PublicHttp, url: str, service_key: str, params: Mapping[str, str], where: str
) -> tuple[Fetched, list[dict[str, Any]], int | None]:
    try:
        fetched = http.get(
            url, params={"serviceKey": service_key, "resultType": "json", **params}, allow=DENIED
        )
    except ProviderError as exc:
        if str(exc).endswith("HTTP 429"):
            raise QuotaExhausted(
                f"{where}: HTTP 429 — 재시도 뒤에도 거부(일일 트래픽 한도) — 다음 실행이 이어 받는다"
            ) from None
        raise
    if fetched.status in DENIED:
        number = dataset_of(url)
        raise ProviderError(
            f"{where}: HTTP {fetched.status} — data.go.kr 활용신청 필요(데이터셋 {number or '?'}) — 신청 전·승인 대기·"
            "일시중지이거나 키가 다른 계정의 것"
        )
    rows, total = parse(fetched, where)
    return fetched, rows, total


__all__ = [
    "DATASETS",
    "DENIED",
    "HINTS",
    "OK_CODES",
    "QuotaExhausted",
    "call",
    "dataset_of",
    "normalize_service_key",
    "parse",
]
