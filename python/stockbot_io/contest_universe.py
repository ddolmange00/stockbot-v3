"""모의투자 대회 거래 가능 종목 — 정의(고정 기준일·지수·건수)와 읽기 API :func:`load_contest_universe`.

한국투자증권 '한투모투배틀' AI리그(2026-10-12 ~ 11-20) 규정: 거래 가능 종목 = 코스피200 · 코스닥150 구성종목, 2026-09-21
기준으로 고정(대회 중 편입·제외와 무관). 봇의 모의(paper) 계좌가 이 목록 밖 종목에 주문하지 않게 하는 입력이다(Shadow 무관).
여기는 목록을 읽어 돌려줄 뿐 주문 판정을 하지 않는다 — 막는 일은 소비자(주문 경로) 몫이다.

저장 = lake ``canonical/relations`` 의 ``source=krx_index/period=2026`` 파티션(``relations.v1`` · Rust ``stock_lake`` 가 쓰고
읽는 Parquet — 모의 러너는 ``rust/stock-host/src/execution/kis_venue.rs`` ``load_contest_universe`` 로 같은 파티션을 읽는다).
2026-10-04 KRX 지수 홈페이지(``index.krx.co.kr``) 구성종목 탭에서 한 번 받았다. 그 수집기(``krx_index_constituents`` ·
``jobs.collect_contest_universe``)는 2026-10-18 지웠다(리드 — 약관: robots ``Disallow: /`` · KRX 법적고지의 사전 동의 없는
복제·배포 금지, ``docs/research/2026-10-18-source-terms-addendum.md`` A5 · K4). 저장된 목록은 그대로 둔다 — 대회 규정이
기준일을 고정하므로 다시 받을 일이 없고, 이 모듈은 읽기만 한다. 날마다 바뀌는 지수 구성종목(분석 커버리지 등)은 KIS 종목 마스터
지수 표지 스냅샷 :mod:`stockbot_io.kr_index_membership` 이 맡는다(대회 목록과 섞지 않는다).
한 행 = 한 (지수, 기준일, 종목) 간선 — ``source_relation_kind = INDEX_CONSTITUENT`` · ``period = 2026-09-21`` · ``attrs_json`` 의
``code`` · ``name`` · ``index`` · ``base_date`` · ``source_url`` · ``response_sha256`` · 행 열 ``ingested_at_ns`` = 수신 순간 ·
``dst_instrument_id`` = symbol master 영구 id(판정 못 하면 null).

건수 계약(정확히 같아야 한다 — 범위가 아니다): KOSPI200 **201** · KOSDAQ150 **150** = 351. 코스피200 정원은 200 이지만 2026-08-26
한화머시너리앤서비스홀딩스(``0220W0``)가 제외 종목 없이 편입됐고(KRX 지수 홈페이지 코스피 200 구성종목 변경내역 — 분할 신설
임시 편입) 2026-09-18 · 09-21 · 09-22 · 10-02 조회 모두 201 이다. 그 종목을 대회 거래 대상으로 볼지는 이 모듈이 정하지 않는다
(원천 그대로 싣고 건수만 고정). 같은 기준일을 다시 받아 응답이 바뀌었으면 지수마다 가장 늦게 받은 응답(sha)의 간선만 목록이다
(relations 는 덧붙이기만 하므로 빠진 종목은 옛 sha 간선으로 남는다). 읽은 목록이 이 계약과 다르면 :class:`ContestUniverseError` — 빈 목록이나 일부 목록을 돌려주지
않는다(NOT_READY).
"""

from __future__ import annotations

import json
import re
from collections.abc import Iterator, Mapping
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path
from typing import Any

import stockcore

from .normalize.relations import node

DATASET = "relations"
#: 저장된 목록의 원천 id(수집 당시 KRX 지수 홈페이지 수집기의 것 — 파티션 · 간선이 이 이름으로 남아 있다).
SOURCE_ID = "krx_index"
SOURCE_RELATION_KIND = "INDEX_CONSTITUENT"
#: KRX 단축코드 — 6자 대문자 영숫자(ASCII, ``0220W0`` 처럼 영문을 섞는다).
CODE_RE = re.compile(r"[0-9A-Z]{6}")
#: 지수 → 간선 출발 노드(``krx_index:<지수>``).
INDEX_NODES: dict[str, str] = {label: node(SOURCE_ID, label) for label in ("KOSPI200", "KOSDAQ150")}


class ContestUniverseError(RuntimeError):
    """대회 유니버스를 읽을 수 없거나 계약과 다르다 — 호출자는 NOT_READY 로 다룬다."""


@dataclass(frozen=True, slots=True)
class ContestDefinition:
    contest_id: str
    base_date: date
    #: 지수 → 정확한 구성종목 수(이 기준일의 원천 실측).
    expected: Mapping[str, int]

    @property
    def total(self) -> int:
        return sum(self.expected.values())

    @property
    def period(self) -> str:
        return self.base_date.isoformat()


HANTOO_MTB_2026 = ContestDefinition(
    contest_id="hantoo_mtb_2026",
    base_date=date(2026, 9, 21),
    expected={"KOSPI200": 201, "KOSDAQ150": 150},
)
CONTESTS: dict[str, ContestDefinition] = {HANTOO_MTB_2026.contest_id: HANTOO_MTB_2026}


@dataclass(frozen=True, slots=True)
class ContestMember:
    code: str
    name: str
    index: str
    base_date: date
    instrument_id: str | None
    source_url: str
    response_sha256: str
    fetched_at_ns: int


@dataclass(frozen=True)
class ContestUniverse:
    contest: ContestDefinition
    members: tuple[ContestMember, ...]
    generation: int
    source_revisions: tuple[str, ...]
    codes: frozenset[str] = field(init=False)

    def __post_init__(self) -> None:
        object.__setattr__(self, "codes", frozenset(m.code for m in self.members))

    def __contains__(self, code: object) -> bool:
        return code in self.codes

    def __iter__(self) -> Iterator[ContestMember]:
        return iter(self.members)

    def __len__(self) -> int:
        return len(self.members)


def partition_of(contest: ContestDefinition) -> str:
    """``relations`` 데이터셋 아래 상대 경로(``source=krx_index/period=2026``)."""
    return str(stockcore.relations_partition(SOURCE_ID, contest.period))


def members_from_rows(
    rows: list[Mapping[str, Any]], contest: ContestDefinition
) -> tuple[ContestMember, ...]:
    """파티션 행 → 대회 구성원(지수·코드 순). 계약과 다르면 :class:`ContestUniverseError`."""
    nodes = {INDEX_NODES[label]: label for label in contest.expected}
    latest: dict[str, Mapping[str, Any]] = {}
    for row in rows:
        if (
            row["source_id"] != SOURCE_ID
            or row["source_relation_kind"] != SOURCE_RELATION_KIND
            or row["period"] != contest.period
            or row["src_node"] not in nodes
        ):
            continue
        key = row["source_edge_id"]
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    parsed: list[tuple[Mapping[str, Any], dict[str, Any], str]] = []
    #: 지수 → (가장 늦은 수신 시각, 그 응답 sha). 한 응답의 간선은 모두 같은 수신 시각·sha 다.
    newest: dict[str, tuple[int, str]] = {}
    for row in latest.values():
        attrs = json.loads(row["attrs_json"])
        index = nodes[row["src_node"]]
        if attrs.get("index") != index or attrs.get("base_date") != contest.period:
            raise ContestUniverseError(f"{row['edge_id']}: attrs 의 지수·기준일이 간선과 다르다")
        sha = str(attrs.get("response_sha256", ""))
        at = int(row["ingested_at_ns"])
        if index not in newest or at > newest[index][0]:
            newest[index] = (at, sha)
        parsed.append((row, attrs, index))
    for index, (at, sha) in newest.items():
        if any(
            i == index and int(r["ingested_at_ns"]) == at and a.get("response_sha256") != sha
            for r, a, i in parsed
        ):
            raise ContestUniverseError(
                f"{contest.contest_id}: {index} 같은 수신 시각에 응답 sha 가 둘이다"
            )
    members: list[ContestMember] = []
    for row, attrs, index in parsed:
        # 가장 늦게 받은 응답에 없던 종목은 옛 sha 의 간선으로만 남는다 — 그 응답의 목록이 아니다.
        if attrs.get("response_sha256") != newest[index][1]:
            continue
        code = str(attrs.get("code", ""))
        if not CODE_RE.fullmatch(code) or row["dst_node"] != f"krx:{code}":
            raise ContestUniverseError(f"{row['edge_id']}: 종목코드 {code!r} 형식·노드 불일치")
        members.append(
            ContestMember(
                code=code,
                name=str(attrs.get("name", "")),
                index=index,
                base_date=contest.base_date,
                instrument_id=row["dst_instrument_id"],
                source_url=str(attrs.get("source_url", "")),
                response_sha256=str(attrs.get("response_sha256", "")),
                fetched_at_ns=int(row["ingested_at_ns"]),
            )
        )
    for index, expected in contest.expected.items():
        count = sum(m.index == index for m in members)
        if count != expected:
            raise ContestUniverseError(
                f"{contest.contest_id}: {index} 구성종목 {count}개 ≠ 계약 {expected}개"
            )
    codes = [m.code for m in members]
    if len(set(codes)) != len(codes):
        raise ContestUniverseError(f"{contest.contest_id}: 두 지수에 같은 종목코드가 있다")
    members.sort(key=lambda m: (list(contest.expected).index(m.index), m.code))
    return tuple(members)


def load_contest_universe(
    canonical_root: str | Path,
    contest: str | ContestDefinition = HANTOO_MTB_2026,
    *,
    verify: str = "sha256",
) -> ContestUniverse:
    """lake ``canonical`` 루트(``data/lake/canonical``)에서 대회 유니버스를 읽는다.

    파티션이 없거나, 격리된 파일이 있거나, 건수·중복·형식이 계약과 다르면 :class:`ContestUniverseError`.
    """
    definition = CONTESTS[contest] if isinstance(contest, str) else contest
    root = str(canonical_root)
    partition = partition_of(definition)
    current = stockcore.lake_current_generation(root, DATASET, partition)
    if current is None:
        raise ContestUniverseError(
            f"{definition.contest_id}: {DATASET}/{partition} 가 커밋되지 않았다 — 저장된 대회 목록이 없다(수집기는 2026-10-18 제거)"
        )
    read = stockcore.lake_read_rows(root, DATASET, partition, verify=verify)
    if read["quarantined"]:
        raise ContestUniverseError(f"{definition.contest_id}: {partition} 에 격리된 파일이 있다")
    members = members_from_rows(read["rows"], definition)
    return ContestUniverse(
        contest=definition,
        members=members,
        generation=int(read["generation"]),
        source_revisions=tuple(
            r for r in read["source_revisions"] if r.startswith(f"{SOURCE_ID}:")
        ),
    )


__all__ = [
    "CODE_RE",
    "CONTESTS",
    "DATASET",
    "HANTOO_MTB_2026",
    "INDEX_NODES",
    "SOURCE_ID",
    "SOURCE_RELATION_KIND",
    "ContestDefinition",
    "ContestMember",
    "ContestUniverse",
    "ContestUniverseError",
    "load_contest_universe",
    "members_from_rows",
    "partition_of",
]
