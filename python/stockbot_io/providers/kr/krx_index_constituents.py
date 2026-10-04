"""KRX 지수 홈페이지(index.krx.co.kr) 지수 구성종목 → lake ``relations.v1`` 간선(지수 → 구성종목).

원천 = KRX 지수 홈페이지의 지수 상세의 구성종목 탭(``MKD03040101T3.jsp``). 화면이 부르는 경로 그대로 두 번 부른다:

1. ``GET /contents/COM/GenerateOTP.jspx?bld=/IDX/03/0304/03040101/mkd03040101T3_01&name=form`` → 일회용 코드(본문 텍스트).
2. ``GET /contents/IDX/99/IDX99000001.jspx?code=<1의 코드>&ind_tp_cd=..&idx_ind_cd=..&idx_id=..&lang=ko&compst_isu_tp=1
   &schdate=<YYYYMMDD>`` → ``{"output": [{"isu_cd", "isu_nm", "tdd_clsprc", "fluc_tp_cd", "cmpprevdd_prc", "updn_rate",
   "acc_trdval", "mktcap"}, ...]}`` — 조회일의 구성종목 한 행씩(값은 전부 문자열).

로그인·키가 필요 없다(2026-10-04 실호출 확인 — 같은 화면의 KRX 정보데이터시스템 ``data.krx.co.kr`` [11006]
``MDCSTAT00601`` 은 로그인 화면으로 돌려보내 쓸 수 없다). 화면은 POST 로 부르지만 같은 인자의 GET 도 같은 바이트를 준다
(2026-09-21 KOSPI200 응답 sha256 이 POST·GET 같음 — 그래서 공통 전송층 :class:`PublicHttp` 의 ``get`` 을 쓴다).
``schdate`` 는 실제로 반영된다: 같은 구성종목인 09-18 · 09-21 · 09-22 응답의 삼성전자 종가가 261,000 · 274,000 · 276,500 으로
그날 값이다.

지수 식별(같은 사이트의 지수 목록 ``mkd03040100`` 응답에서 확인): 코스피 200 = ``ind_tp_cd=1`` · ``idx_ind_cd=028`` ·
``idx_id=K2G01P`` · 코스닥 150 = ``2`` · ``203`` · ``Q5G01P``.

이 모듈이 내리는 판정은 원문 형식뿐이다: 본문이 JSON 이 아니거나(로그인 화면 등) ``output`` 이 없거나 비었거나, 종목코드가
6자 대문자 영숫자가 아니거나(2024 년부터 KRX 단축코드는 ``0220W0`` 처럼 영문을 섞는다 — 숫자만 검사하면 실제 구성종목을
버린다), 이름이 비었거나, 같은 코드가 두 번 오면 :class:`ProviderError` 다. 지수별 구성종목 수가 맞는지는 쓰는 쪽(대회
유니버스 :mod:`stockbot_io.contest_universe`)이 정한다 — 지수 정원과 실제 수는 분할 신설 임시 편입 등으로 다를 수 있다.

간선(``relations.v1``): ``source_id`` = ``krx_index`` · ``source_edge_id`` = ``<지수>:<기준일>:<코드>`` · ``relation_kind`` =
``OTHER`` · ``source_relation_kind`` = ``INDEX_CONSTITUENT`` · ``src_node`` = ``krx_index:<지수>`` · ``dst_node`` =
``krx:<코드>`` · ``period`` = 기준일 ISO · ``attrs`` = 지수·지수 id·코드·이름·기준일·원천 URL·응답 sha256. 가용 시각 = 응답
수신 순간(원천이 공개 시각을 주지 않는다 — 지어내지 않는다). 판단 권한 0: 목록을 옮기기만 한다.
"""

from __future__ import annotations

import json
import re
from collections.abc import Mapping
from dataclasses import dataclass
from datetime import date
from typing import Any
from urllib.parse import urlencode

from ...normalize.relations import node, relation_row
from ..base import ProviderError, as_text
from ..public_http import PublicHttp

SOURCE_ID = "krx_index"
PROVIDER_VERSION = "1.0.0"
SOURCE_RELATION_KIND = "INDEX_CONSTITUENT"
RELATION_KIND = "OTHER"
SITE = "https://index.krx.co.kr"
OTP_URL = f"{SITE}/contents/COM/GenerateOTP.jspx"
DATA_URL = f"{SITE}/contents/IDX/99/IDX99000001.jspx"
PAGE_URL = f"{SITE}/contents/MKD/03/0304/03040101/MKD03040101T3.jsp"
#: 구성종목 탭의 "구성종목" 격자(시가총액 열 포함). ``_02`` 는 시가총액 없는 같은 목록, ``_03`` 은 변경 내역.
BLD = "/IDX/03/0304/03040101/mkd03040101T3_01"
ROWS_KEY = "output"
CODE_FIELD = "isu_cd"
NAME_FIELD = "isu_nm"
#: KRX 단축코드 — 6자 대문자 영숫자(ASCII).
CODE_RE = re.compile(r"[0-9A-Z]{6}")
#: 일회용 코드 상한(실측 216자). 로그인·오류 화면이 오면 길이·문자로 걸린다.
MAX_OTP_LEN = 1024
DEFAULT_TIMEOUT_S = 30.0


@dataclass(frozen=True, slots=True)
class KrxIndex:
    """KRX 지수 홈페이지의 지수 식별(지수 목록 응답의 ``ind_tp_cd`` · ``idx_ind_cd`` · ``idx_id`` · ``idx_upmid_cd``)."""

    label: str
    ind_tp_cd: str
    idx_ind_cd: str
    idx_id: str
    upmid_cd: str

    @property
    def node(self) -> str:
        return node(SOURCE_ID, self.label)


INDEXES: dict[str, KrxIndex] = {
    "KOSPI200": KrxIndex("KOSPI200", "1", "028", "K2G01P", "0102"),
    "KOSDAQ150": KrxIndex("KOSDAQ150", "2", "203", "Q5G01P", "0103"),
}


@dataclass(frozen=True, slots=True)
class Constituent:
    code: str
    name: str


@dataclass(frozen=True, slots=True)
class IndexSnapshot:
    """한 지수·한 기준일의 구성종목 응답 하나."""

    index: KrxIndex
    base_date: date
    #: 재현 가능한 조회 주소(일회용 코드 없음 — 코드는 매번 새로 받는다).
    source_url: str
    #: 사람이 여는 화면 주소.
    page_url: str
    received_ns: int
    #: 응답 본문 바이트의 sha256 hex.
    sha256: str
    members: tuple[Constituent, ...]

    @property
    def revision(self) -> str:
        """계보 한 줄 — 같은 응답 바이트면 같은 문자열."""
        return f"{SOURCE_ID}:{self.index.label}:{self.base_date.isoformat()}:sha256={self.sha256}"


def query_params(index: KrxIndex, base_date: date) -> dict[str, str]:
    return {
        "ind_tp_cd": index.ind_tp_cd,
        "idx_ind_cd": index.idx_ind_cd,
        "idx_id": index.idx_id,
        "lang": "ko",
        "compst_isu_tp": "1",
        "schdate": base_date.strftime("%Y%m%d"),
    }


def source_url_of(index: KrxIndex, base_date: date) -> str:
    return f"{DATA_URL}?{urlencode({'bld': BLD, **query_params(index, base_date)})}"


def page_url_of(index: KrxIndex) -> str:
    return f"{PAGE_URL}?{urlencode({'upmidCd': index.upmid_cd, 'idxCd': index.ind_tp_cd + index.idx_ind_cd, 'idxId': index.idx_id})}"


def _otp(http: PublicHttp, timeout_s: float) -> str:
    fetched = http.get(OTP_URL, params={"bld": BLD, "name": "form"}, timeout=timeout_s)
    text = (fetched.body or b"").decode("ascii", errors="replace").strip()
    if not text or len(text) > MAX_OTP_LEN or any(c.isspace() or c in "<>�" for c in text):
        raise ProviderError(
            f"{fetched.url_label}: 일회용 코드가 아닌 응답({len(fetched.body or b'')} 바이트)"
        )
    return text


def parse_constituents(body: bytes, label: str) -> tuple[Constituent, ...]:
    """응답 본문 → 구성종목(원문 순서). 형식 위반은 :class:`ProviderError`."""
    try:
        document = json.loads(body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        head = body[:60].decode("utf-8", errors="replace").replace("\n", " ")
        raise ProviderError(
            f"{label}: JSON 이 아닌 응답 ({type(exc).__name__}, 앞부분 {head!r})"
        ) from exc
    rows = document.get(ROWS_KEY) if isinstance(document, dict) else None
    if not isinstance(rows, list):
        raise ProviderError(f"{label}: 응답에 {ROWS_KEY!r} 목록이 없다")
    if not rows:
        raise ProviderError(f"{label}: 구성종목 0행 — 기준일이 비거래일이거나 원천이 비었다")
    out: list[Constituent] = []
    seen: set[str] = set()
    for i, row in enumerate(rows):
        if not isinstance(row, dict):
            raise ProviderError(f"{label}: output[{i}] 가 객체가 아니다")
        code = as_text(row.get(CODE_FIELD))
        name = " ".join(as_text(row.get(NAME_FIELD)).split())
        if not CODE_RE.fullmatch(code):
            raise ProviderError(
                f"{label}: output[{i}] 종목코드 {code!r} 가 6자 대문자 영숫자가 아니다"
            )
        if not name:
            raise ProviderError(f"{label}: output[{i}] ({code}) 종목명이 비었다")
        if code in seen:
            raise ProviderError(f"{label}: 종목코드 {code} 가 두 번 왔다")
        seen.add(code)
        out.append(Constituent(code, name))
    return tuple(out)


def fetch_constituents(
    http: PublicHttp,
    index: KrxIndex,
    base_date: date,
    *,
    timeout_s: float = DEFAULT_TIMEOUT_S,
) -> IndexSnapshot:
    """일회용 코드 → 구성종목 조회. HTTP·형식 실패는 :class:`ProviderError`."""
    code = _otp(http, timeout_s)
    fetched = http.get(
        DATA_URL, params={"code": code, **query_params(index, base_date)}, timeout=timeout_s
    )
    label = f"{SOURCE_ID}:{index.label}:{base_date.isoformat()}"
    members = parse_constituents(fetched.body or b"", label)
    return IndexSnapshot(
        index=index,
        base_date=base_date,
        source_url=source_url_of(index, base_date),
        page_url=page_url_of(index),
        received_ns=int(fetched.received_ns),
        sha256=fetched.sha256,
        members=members,
    )


def attrs_of(snapshot: IndexSnapshot, member: Constituent) -> dict[str, Any]:
    return {
        "index": snapshot.index.label,
        "index_id": snapshot.index.idx_id,
        "code": member.code,
        "name": member.name,
        "base_date": snapshot.base_date.isoformat(),
        "source_url": snapshot.source_url,
        "response_sha256": snapshot.sha256,
    }


def edge_rows(
    snapshot: IndexSnapshot, instrument_ids: Mapping[str, str] | None = None
) -> list[dict[str, Any]]:
    """간선 행(revision 0, ``_rev`` = 응답 계보). ``instrument_ids`` = 코드 → symbol master 영구 id(없으면 None)."""
    ids = instrument_ids or {}
    out: list[dict[str, Any]] = []
    for member in snapshot.members:
        row = relation_row(
            source_id=SOURCE_ID,
            source_edge_id=f"{snapshot.index.label}:{snapshot.base_date.isoformat()}:{member.code}",
            relation_kind=RELATION_KIND,
            source_relation_kind=SOURCE_RELATION_KIND,
            src_node=snapshot.index.node,
            dst_node=node("krx", member.code),
            dst_instrument_id=ids.get(member.code),
            period=snapshot.base_date.isoformat(),
            attrs=attrs_of(snapshot, member),
            ingested_at_ns=snapshot.received_ns,
            available_at_ns=snapshot.received_ns,
        )
        row["_rev"] = snapshot.revision
        out.append(row)
    return out


__all__ = [
    "BLD",
    "CODE_RE",
    "DATA_URL",
    "INDEXES",
    "OTP_URL",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "SOURCE_RELATION_KIND",
    "Constituent",
    "IndexSnapshot",
    "KrxIndex",
    "attrs_of",
    "edge_rows",
    "fetch_constituents",
    "page_url_of",
    "parse_constituents",
    "source_url_of",
]
