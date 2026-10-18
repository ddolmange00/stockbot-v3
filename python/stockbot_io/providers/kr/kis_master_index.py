"""KIS 공개 종목 마스터의 지수 편입 표지 → KOSPI200 · KOSDAQ150 구성종목 스냅샷 → lake ``relations.v1`` 간선.

원천 = 한국투자증권이 키 없이 배포하는 종목 마스터 zip 두 개(``kospi_code.mst.zip`` · ``kosdaq_code.mst.zip``, 주소 ·
꼬리 길이 · 머리 블록 칸은 :mod:`stockbot.markets.kr.sources.kis_sector_master` 의 것을 그대로 쓴다 — 같은 파일을 업종 분류와
종목명 사전이 이미 읽는다). KRX 지수 홈페이지(``index.krx.co.kr``) 구성종목 수집기를 대신한다(리드 2026-10-18: robots
``Disallow: /`` · KRX 법적고지의 사전 동의 없는 복제·배포 금지, ``docs/research/2026-10-18-source-terms-addendum.md`` A5 · K4).

레코드 꼬리(고정폭 ascii) 안의 표지 — 칸 폭은 KIS 공식 파서(``koreainvestment/open-trading-api``
``stocks_info/kis_kospi_code_mst.py`` · ``kis_kosdaq_code_mst.py`` 의 ``field_specs`` · ``part2_columns``)를 그대로 옮겨 오프셋을
계산한다(:data:`KOSPI_TAIL_FIELDS` · :data:`KOSDAQ_TAIL_FIELDS`):

* KOSPI ``KOSPI200섹터업종`` = 꼬리 18바이트째(아홉 번째 칸) — ``0``·공백 = 비편입, ``1``-``9``·``A``·``B`` = 편입(값은 KOSPI200
  섹터 코드).
* KOSDAQ ``KOSDAQ150지수여부`` = 꼬리 **35**바이트째(스물여섯 번째 칸 — 앞에 1바이트 표지 스무 개) — ``Y`` = 편입, ``N``·공백 =
  비편입.

2026-10-18 리드 대조: 이 두 표지가 2026-09-21 기준 대회 목록과 같은 351 코드(KOSPI200 201 · KOSDAQ150 150)를 준다.

형식 판정(조용한 오프셋 어긋남 금지 — 어긋나면 원인 코드를 단 :class:`KisMasterIndexError`, 아무것도 쓰지 않는다):

* ``MASTER_ZIP_UNREADABLE`` zip 이 아니거나 비었다.
* ``MASTER_TAIL_UNPARSED`` 꼬리보다 짧은 줄, 꼬리가 ascii 가 아닌 줄, 주식(그룹 ``ST``) 행 0, 편입 종목의 단축코드가 6자 대문자
  영숫자가 아니거나 같은 코드가 두 번.
* ``INDEX_FLAG_UNEXPECTED`` 주식 행의 표지 값이 허용 집합 밖 — KOSPI 쪽은 이웃 칸(지배구조 · KOSPI100)이 ``Y``/``N`` 이라
  한 칸 밀리면 여기서 걸린다. KOSDAQ 쪽 이웃 칸도 ``Y``/``N`` 이라 값 검사만으로는 밀림을 못 잡는다 — 건수가 잡는다.
* ``INDEX_COUNT_IMPLAUSIBLE`` 편입 수가 :data:`COUNT_BOUNDS` 밖(정원 200 · 150 ± 10 — 분할 신설 임시 편입 등으로 정원과
  다를 수 있어 정확 일치가 아니라 오프셋 건전성 검사다; 정확 건수 계약은 대회 목록 :mod:`stockbot_io.contest_universe` 몫).
* ``MEMBER_NAME_EMPTY`` 편입 종목의 이름이 비었다.

편입은 주식(그룹 ``ST``) 행만 센다(리드 대조가 ``ST`` 기준). 주식이 아닌 행에 표지가 서 있으면 버리지 않고 건수를
:attr:`IndexList.non_stock_flagged` 로 드러낸다.

간선(``relations.v1``): ``source_id`` = ``kis_master_index`` · ``source_edge_id`` = ``<지수>:<스냅샷 날짜>:<코드>`` ·
``relation_kind`` = ``OTHER`` · ``source_relation_kind`` = ``INDEX_CONSTITUENT`` · ``src_node`` = ``kis_master_index:<지수>`` ·
``dst_node`` = ``krx:<코드>`` · ``period`` = 스냅샷 날짜(수신 순간의 KST 날짜) · ``attrs`` = 지수 · 코드 · 이름 · 날짜 · 그
지수 마스터 zip 의 sha256 · 원천 URL · 스냅샷 sha256(두 zip sha 의 합성 — 하루 안에 어느 한쪽 바이트만 바뀌어도 그날 모든 간선이
새 revision 이 되어 한 스냅샷이 한 수신 시각으로 모인다). 가용 시각 = 스냅샷 수신 순간(두 zip 중 늦게 받은 쪽 — 원천이 공개
시각을 주지 않는다, 지어내지 않는다). 판단 권한 0: 표지를 옮기기만 한다.
"""

from __future__ import annotations

import hashlib
import re
from collections.abc import Mapping
from dataclasses import dataclass
from datetime import UTC, date, datetime
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.kr.sources.kis_sector_master import (
    _MASTER_TAIL_BYTES,
    _NAME_START,
    _OFF_CODE,
    _OFF_GROUP,
    MASTER_URLS,
    KisMasterParseError,
    unzip_master,
)

from ...normalize.relations import node, relation_row
from ..base import ProviderError
from ..public_http import Fetched, PublicHttp

SOURCE_ID = "kis_master_index"
PROVIDER_VERSION = "1.0.0"
SOURCE_RELATION_KIND = "INDEX_CONSTITUENT"
RELATION_KIND = "OTHER"
KST = ZoneInfo("Asia/Seoul")
#: KRX 단축코드 — 6자 대문자 영숫자(ASCII, 2024 년부터 ``0220W0`` 처럼 영문을 섞는다).
CODE_RE = re.compile(r"[0-9A-Z]{6}")
STOCK_GROUP = "ST"
DEFAULT_TIMEOUT_S = 60.0
MIN_INTERVAL_S = 0.5

#: KOSPI 꼬리 앞 칸(공식 파서 ``part2_columns`` · ``field_specs`` 의 앞부분, 이름 · 바이트 폭).
KOSPI_TAIL_FIELDS: tuple[tuple[str, int], ...] = (
    ("그룹코드", 2), ("시가총액규모", 1), ("지수업종대분류", 4), ("지수업종중분류", 4), ("지수업종소분류", 4),
    ("제조업", 1), ("저유동성", 1), ("지배구조지수종목", 1), ("KOSPI200섹터업종", 1), ("KOSPI100", 1),
)  # fmt: skip
#: KOSDAQ 꼬리 앞 칸(같은 출처).
KOSDAQ_TAIL_FIELDS: tuple[tuple[str, int], ...] = (
    ("증권그룹구분코드", 2), ("시가총액 규모 구분 코드 유가", 1), ("지수업종 대분류 코드", 4),
    ("지수 업종 중분류 코드", 4), ("지수업종 소분류 코드", 4), ("벤처기업 여부", 1), ("저유동성종목 여부", 1),
    ("KRX 종목 여부", 1), ("ETP 상품구분코드", 1), ("KRX100 종목 여부", 1), ("KRX 자동차 여부", 1),
    ("KRX 반도체 여부", 1), ("KRX 바이오 여부", 1), ("KRX 은행 여부", 1), ("기업인수목적회사여부", 1),
    ("KRX 에너지 화학 여부", 1), ("KRX 철강 여부", 1), ("단기과열종목구분코드", 1), ("KRX 미디어 통신 여부", 1),
    ("KRX 건설 여부", 1), ("(코스닥)투자주의환기종목여부", 1), ("KRX 증권 구분", 1), ("KRX 선박 구분", 1),
    ("KRX섹터지수 보험여부", 1), ("KRX섹터지수 운송여부", 1), ("KOSDAQ150지수여부", 1),
)  # fmt: skip


def field_offset(fields: tuple[tuple[str, int], ...], name: str) -> int:
    """꼬리 안 ``name`` 칸의 시작 바이트(앞 칸 폭의 합)."""
    offset = 0
    for label, width in fields:
        if label == name:
            return offset
        offset += width
    raise KeyError(name)


@dataclass(frozen=True, slots=True)
class IndexFlag:
    """한 지수의 편입 표지 — 어느 마스터의 꼬리 몇 바이트째, 어떤 값이 편입·비편입인가."""

    label: str
    market: str
    offset: int
    members: frozenset[str]
    non_members: frozenset[str]

    @property
    def node(self) -> str:
        return node(SOURCE_ID, self.label)

    @property
    def url(self) -> str:
        return MASTER_URLS[self.market]


INDEXES: dict[str, IndexFlag] = {
    "KOSPI200": IndexFlag(
        "KOSPI200",
        "KOSPI",
        field_offset(KOSPI_TAIL_FIELDS, "KOSPI200섹터업종"),
        frozenset("123456789AB"),
        frozenset({"0", " "}),
    ),
    "KOSDAQ150": IndexFlag(
        "KOSDAQ150",
        "KOSDAQ",
        field_offset(KOSDAQ_TAIL_FIELDS, "KOSDAQ150지수여부"),
        frozenset({"Y"}),
        frozenset({"N", " "}),
    ),
}
#: 지수 → 편입 수 허용 범위(오프셋 건전성 — 모듈 docstring). 테스트는 이 사전을 바꿔 작은 fixture 를 통과시킨다.
COUNT_BOUNDS: dict[str, tuple[int, int]] = {"KOSPI200": (190, 210), "KOSDAQ150": (140, 160)}


class KisMasterIndexError(ProviderError):
    """마스터에서 지수 표지를 읽지 못했다 — ``cause`` = 원인 코드(모듈 docstring)."""

    def __init__(self, cause: str, message: str) -> None:
        super().__init__(f"{cause}: {message}")
        self.cause = cause


@dataclass(frozen=True, slots=True)
class Constituent:
    code: str
    name: str
    #: 그 코드 행의 표지 원값(KOSPI200 = 섹터 코드, KOSDAQ150 = ``Y``).
    flag: str


@dataclass(frozen=True, slots=True)
class IndexList:
    """한 지수의 편입 목록(마스터 원문 순서) + 주식이 아닌 행에 선 표지 수."""

    index: IndexFlag
    members: tuple[Constituent, ...]
    non_stock_flagged: int


@dataclass(frozen=True, slots=True)
class MasterFile:
    """받은 마스터 zip 하나의 수신 사실."""

    market: str
    url: str
    received_ns: int
    #: zip 바이트의 sha256 hex · 크기.
    sha256: str
    size: int
    #: 안의 ``*.mst`` 바이트의 sha256 hex · 크기.
    mst_sha256: str
    mst_size: int

    def revision(self, as_of: date) -> str:
        """계보 한 줄 — 같은 zip 바이트면 같은 문자열."""
        return (
            f"{SOURCE_ID}:{self.market}:{as_of.isoformat()}:sha256={self.sha256}:bytes={self.size}"
        )


@dataclass(frozen=True, slots=True)
class MembershipSnapshot:
    """두 마스터 한 번씩 받은 스냅샷 하나 — 지수 → 편입 목록."""

    as_of: date
    #: 스냅샷 수신 순간 = 두 zip 중 늦게 받은 쪽(간선의 ``ingested_at_ns`` · ``available_at_ns``).
    received_ns: int
    masters: Mapping[str, MasterFile]
    lists: Mapping[str, IndexList]

    @property
    def sha256(self) -> str:
        """스냅샷 식별 — 두 zip sha 의 합성(시장 이름 순)."""
        text = ";".join(f"{m}={self.masters[m].sha256}" for m in sorted(self.masters))
        return hashlib.sha256(text.encode("ascii")).hexdigest()

    @property
    def revisions(self) -> list[str]:
        return [self.masters[m].revision(self.as_of) for m in sorted(self.masters)]

    def codes(self) -> set[str]:
        return {c.code for lst in self.lists.values() for c in lst.members}


def kst_date(at_ns: int) -> date:
    return datetime.fromtimestamp(at_ns / 1e9, UTC).astimezone(KST).date()


def _ascii(block: bytes, start: int, end: int, *, market: str, line_no: int) -> str:
    try:
        return block[start:end].decode("ascii")
    except UnicodeDecodeError as exc:
        raise KisMasterIndexError(
            "MASTER_TAIL_UNPARSED", f"{market} {line_no}행: 꼬리 {start}..{end} 가 ascii 가 아니다"
        ) from exc


def parse_index_flags(raw: bytes, index: IndexFlag) -> IndexList:
    """마스터 ``*.mst`` 원시 바이트 → 그 지수의 편입 목록. **바이트 기준**으로 자른다(``kis_sector_master`` docstring:
    cp949 로 디코드한 뒤 자르면 한글 폭 때문에 줄마다 어긋난다). 종목명만 cp949 로 디코드한다."""
    market = index.market
    tail = _MASTER_TAIL_BYTES[market]
    members: list[Constituent] = []
    seen: set[str] = set()
    stock_rows = 0
    non_stock_flagged = 0
    for line_no, line in enumerate(raw.split(b"\n"), start=1):
        if not line.strip():
            continue
        if len(line) <= tail:
            raise KisMasterIndexError(
                "MASTER_TAIL_UNPARSED",
                f"{market} {line_no}행: {len(line)} 바이트 ≤ 꼬리 {tail} 바이트 — 레코드 폭이 바뀌었다",
            )
        head, block = line[:-tail], line[-tail:]
        group = _ascii(block, *_OFF_GROUP, market=market, line_no=line_no)
        flag = _ascii(block, index.offset, index.offset + 1, market=market, line_no=line_no)
        if group != STOCK_GROUP:
            if flag in index.members:
                non_stock_flagged += 1
            continue
        stock_rows += 1
        code = _ascii(head, *_OFF_CODE, market=market, line_no=line_no).strip()
        if flag in index.non_members:
            continue
        if flag not in index.members:
            raise KisMasterIndexError(
                "INDEX_FLAG_UNEXPECTED",
                f"{market} {code}: {index.label} 표지(꼬리 {index.offset}바이트) {flag!r} 가 허용 값 밖 — 레이아웃 어긋남",
            )
        if not CODE_RE.fullmatch(code):
            raise KisMasterIndexError(
                "MASTER_TAIL_UNPARSED",
                f"{market} {line_no}행: 단축코드 {code!r} 가 6자 대문자 영숫자가 아니다",
            )
        if code in seen:
            raise KisMasterIndexError(
                "MASTER_TAIL_UNPARSED", f"{market}: 단축코드 {code} 가 두 번 왔다"
            )
        seen.add(code)
        name = " ".join(head[_NAME_START:].decode("cp949", errors="replace").split())
        if not name:
            raise KisMasterIndexError(
                "MEMBER_NAME_EMPTY", f"{market} {code}: {index.label} 편입 종목 이름이 비었다"
            )
        members.append(Constituent(code, name, flag))
    if not stock_rows:
        raise KisMasterIndexError(
            "MASTER_TAIL_UNPARSED",
            f"{market}: 주식(그룹 {STOCK_GROUP}) 행 0 — 빈 파일이거나 레코드 폭이 바뀌었다",
        )
    low, high = COUNT_BOUNDS[index.label]
    if not low <= len(members) <= high:
        raise KisMasterIndexError(
            "INDEX_COUNT_IMPLAUSIBLE",
            f"{index.label}: 편입 {len(members)}개 — 허용 {low}..{high} 밖(꼬리 {index.offset}바이트 표지 어긋남 의심)",
        )
    return IndexList(index=index, members=tuple(members), non_stock_flagged=non_stock_flagged)


def master_file(fetched: Fetched, market: str, url: str) -> tuple[MasterFile, bytes]:
    """받은 zip → (수신 사실, 안의 ``*.mst`` 바이트)."""
    body = fetched.body or b""
    try:
        raw = unzip_master(body)
    except KisMasterParseError as exc:
        raise KisMasterIndexError("MASTER_ZIP_UNREADABLE", f"{market}: {exc}") from exc
    facts = MasterFile(
        market=market,
        url=url,
        received_ns=int(fetched.received_ns),
        sha256=fetched.sha256,
        size=int(fetched.size),
        mst_sha256=hashlib.sha256(raw).hexdigest(),
        mst_size=len(raw),
    )
    return facts, raw


def build_snapshot(fetched: Mapping[str, Fetched]) -> MembershipSnapshot:
    """시장(``KOSPI``·``KOSDAQ``) → 받은 zip 응답 → 스냅샷. 형식 위반은 :class:`KisMasterIndexError`."""
    masters: dict[str, MasterFile] = {}
    raws: dict[str, bytes] = {}
    for market in sorted({i.market for i in INDEXES.values()}):
        if market not in fetched:
            raise KisMasterIndexError("MASTER_ZIP_UNREADABLE", f"{market} 마스터를 받지 않았다")
        masters[market], raws[market] = master_file(fetched[market], market, MASTER_URLS[market])
    lists = {
        label: parse_index_flags(raws[index.market], index) for label, index in INDEXES.items()
    }
    received = max(m.received_ns for m in masters.values())
    return MembershipSnapshot(
        as_of=kst_date(received), received_ns=received, masters=masters, lists=lists
    )


def fetch_snapshot(http: PublicHttp, *, timeout_s: float = DEFAULT_TIMEOUT_S) -> MembershipSnapshot:
    """두 마스터를 한 번씩 받아 스냅샷. HTTP 실패는 :class:`ProviderError`, 형식 실패는 :class:`KisMasterIndexError`."""
    fetched = {
        market: http.get(MASTER_URLS[market], timeout=timeout_s)
        for market in sorted({i.market for i in INDEXES.values()})
    }
    return build_snapshot(fetched)


def attrs_of(snapshot: MembershipSnapshot, index: IndexFlag, member: Constituent) -> dict[str, Any]:
    master = snapshot.masters[index.market]
    return {
        "index": index.label,
        "code": member.code,
        "name": member.name,
        "flag": member.flag,
        "as_of": snapshot.as_of.isoformat(),
        "master_sha256": master.sha256,
        "source_url": master.url,
        "snapshot_sha256": snapshot.sha256,
    }


def edge_rows(
    snapshot: MembershipSnapshot, instrument_ids: Mapping[str, str] | None = None
) -> list[dict[str, Any]]:
    """간선 행(revision 0, ``_rev`` = 그 지수 마스터의 계보). ``instrument_ids`` = 코드 → symbol master 영구 id(없으면 None)."""
    ids = instrument_ids or {}
    period = snapshot.as_of.isoformat()
    out: list[dict[str, Any]] = []
    for label, listed in snapshot.lists.items():
        index = listed.index
        revision = snapshot.masters[index.market].revision(snapshot.as_of)
        for member in listed.members:
            row = relation_row(
                source_id=SOURCE_ID,
                source_edge_id=f"{label}:{period}:{member.code}",
                relation_kind=RELATION_KIND,
                source_relation_kind=SOURCE_RELATION_KIND,
                src_node=index.node,
                dst_node=node("krx", member.code),
                dst_instrument_id=ids.get(member.code),
                period=period,
                attrs=attrs_of(snapshot, index, member),
                ingested_at_ns=snapshot.received_ns,
                available_at_ns=snapshot.received_ns,
            )
            row["_rev"] = revision
            out.append(row)
    return out


__all__ = [
    "CODE_RE",
    "COUNT_BOUNDS",
    "INDEXES",
    "KOSDAQ_TAIL_FIELDS",
    "KOSPI_TAIL_FIELDS",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "SOURCE_RELATION_KIND",
    "Constituent",
    "IndexFlag",
    "IndexList",
    "KisMasterIndexError",
    "MasterFile",
    "MembershipSnapshot",
    "attrs_of",
    "build_snapshot",
    "edge_rows",
    "fetch_snapshot",
    "field_offset",
    "kst_date",
    "parse_index_flags",
]
