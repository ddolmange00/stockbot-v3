"""KOSPI200 · KOSDAQ150 구성종목 — 판정 시각 기준 최신 스냅샷 읽기 API :func:`load_index_membership`.

원천 = KIS 공개 종목 마스터의 지수 편입 표지(:mod:`stockbot_io.providers.kr.kis_master_index`), 수집 = ``python -m
stockbot_io.jobs.collect_kr_index_membership``(매일 한 번). 저장 = lake ``canonical/relations`` 의
``source=kis_master_index/period=<해>`` 파티션(``relations.v1`` — 파티션은 해 단위, 행 ``period`` = 스냅샷의 KST 날짜). 한 행 =
한 (지수, 날짜, 종목) 간선, ``ingested_at_ns`` = 스냅샷 수신 순간(한 스냅샷의 간선은 모두 같다).

PIT: ``as_of_ns`` 에 고른 스냅샷 = ``ingested_at_ns <= as_of_ns`` 인 행 가운데 가장 늦게 받은 것(그 행의 날짜 · 스냅샷 sha).
구성원 = 그 날짜의 간선마다 ``as_of_ns`` 까지의 마지막 revision 가운데 그 스냅샷 sha 를 가진 것 — 같은 날 다시 받아 바이트가
바뀌면 그날 간선 전부가 새 sha 의 revision 으로 덧붙고, 빠진 종목은 옛 sha 로 남는다(relations 는 덧붙이기만 한다). as_of 의
해 파티션을 읽고, 거기 없을 때만 그 전 해 파티션을 읽는다(1월 초의 판정이 12월 말 스냅샷을 쓴다).

없으면 지어내지 않는다: 받은 스냅샷이 하나도 없으면 :class:`IndexMembershipError` (``cause`` = ``NO_SNAPSHOT``), 격리 파일은
``QUARANTINED``, 간선 형식 · 한 수신 시각의 sha 둘 · 빈 지수 · 중복은 ``CORRUPT`` — 호출자는 NOT_READY 로 다룬다. 대회 목록
(:mod:`stockbot_io.contest_universe`, 기준일 고정)으로 대신하지 않는다. 오래된 스냅샷도 그대로 돌려주되 날짜를 함께 준다 —
얼마나 오래된 것까지 쓸지는 소비자가 정한다.
"""

from __future__ import annotations

import json
from collections.abc import Iterator, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path
from typing import Any

import stockcore

from .providers.kr.kis_master_index import (
    CODE_RE,
    INDEXES,
    SOURCE_ID,
    SOURCE_RELATION_KIND,
    kst_date,
)

DATASET = "relations"


class IndexMembershipError(RuntimeError):
    """구성종목 스냅샷을 읽을 수 없다 — ``cause`` = 원인 코드(모듈 docstring). 호출자는 NOT_READY 로 다룬다."""

    def __init__(self, cause: str, message: str) -> None:
        super().__init__(f"{cause}: {message}")
        self.cause = cause


@dataclass(frozen=True, slots=True)
class IndexMember:
    code: str
    name: str
    index: str
    instrument_id: str | None
    master_sha256: str
    source_url: str


@dataclass(frozen=True)
class IndexMembership:
    """한 스냅샷의 두 지수 구성종목(지수 순 → 코드 순)."""

    as_of: date
    received_ns: int
    snapshot_sha256: str
    members: tuple[IndexMember, ...]
    #: 스냅샷을 읽은 파티션 → generation.
    generations: Mapping[str, int]
    source_revisions: tuple[str, ...]
    codes: frozenset[str] = field(init=False)

    def __post_init__(self) -> None:
        object.__setattr__(self, "codes", frozenset(m.code for m in self.members))

    def __contains__(self, code: object) -> bool:
        return code in self.codes

    def __iter__(self) -> Iterator[IndexMember]:
        return iter(self.members)

    def __len__(self) -> int:
        return len(self.members)

    def of(self, index: str) -> tuple[IndexMember, ...]:
        return tuple(m for m in self.members if m.index == index)

    def describe(self) -> str:
        """사람이 읽는 출처 한 줄(원천 · 스냅샷 날짜 · 지수별 수)."""
        counts = " · ".join(f"{label} {len(self.of(label))}" for label in INDEXES)
        return f"KIS 종목마스터 지수 표지 {self.as_of.isoformat()} 스냅샷({counts})"


def partition_of(day: date | str) -> str:
    """``relations`` 데이터셋 아래 상대 경로(``source=kis_master_index/period=<해>``)."""
    period = day if isinstance(day, str) else day.isoformat()
    return str(stockcore.relations_partition(SOURCE_ID, period))


def membership_from_rows(
    rows: Sequence[Mapping[str, Any]], as_of_ns: int
) -> tuple[date, int, str, tuple[IndexMember, ...]]:
    """파티션 행 → ``as_of_ns`` 의 스냅샷(날짜, 수신 순간, 스냅샷 sha, 구성원). 없거나 깨졌으면 :class:`IndexMembershipError`."""
    nodes = {index.node: label for label, index in INDEXES.items()}
    visible = [
        row
        for row in rows
        if row["source_id"] == SOURCE_ID
        and row["source_relation_kind"] == SOURCE_RELATION_KIND
        and row["src_node"] in nodes
        and int(row["ingested_at_ns"]) <= as_of_ns
    ]
    if not visible:
        raise IndexMembershipError(
            "NO_SNAPSHOT",
            f"{as_of_ns} 이전에 받은 {SOURCE_ID} 구성종목 스냅샷이 없다 — collect_kr_index_membership 먼저",
        )
    newest = max(int(row["ingested_at_ns"]) for row in visible)
    picked: set[tuple[str, str]] = set()
    for row in visible:
        if int(row["ingested_at_ns"]) == newest:
            attrs = json.loads(row["attrs_json"])
            picked.add((str(row["period"]), str(attrs.get("snapshot_sha256", ""))))
    if len(picked) != 1:
        raise IndexMembershipError(
            "CORRUPT", f"수신 시각 {newest} 에 스냅샷(날짜·sha)이 {len(picked)}개다"
        )
    ((period, snapshot_sha),) = picked
    latest: dict[str, Mapping[str, Any]] = {}
    for row in visible:
        if row["period"] != period:
            continue
        key = row["source_edge_id"]
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    members: list[IndexMember] = []
    for row in latest.values():
        attrs = json.loads(row["attrs_json"])
        if attrs.get("snapshot_sha256") != snapshot_sha:
            continue  # 고른 스냅샷 전에 받은 바이트에만 있던 종목
        index = nodes[row["src_node"]]
        code = str(attrs.get("code", ""))
        if attrs.get("index") != index or attrs.get("as_of") != period:
            raise IndexMembershipError(
                "CORRUPT", f"{row['edge_id']}: attrs 의 지수·날짜가 간선과 다르다"
            )
        if not CODE_RE.fullmatch(code) or row["dst_node"] != f"krx:{code}":
            raise IndexMembershipError(
                "CORRUPT", f"{row['edge_id']}: 종목코드 {code!r} 형식·노드 불일치"
            )
        members.append(
            IndexMember(
                code=code,
                name=str(attrs.get("name", "")),
                index=index,
                instrument_id=row["dst_instrument_id"],
                master_sha256=str(attrs.get("master_sha256", "")),
                source_url=str(attrs.get("source_url", "")),
            )
        )
    order = list(INDEXES)
    for label in order:
        if not any(m.index == label for m in members):
            raise IndexMembershipError("CORRUPT", f"{period} 스냅샷에 {label} 구성종목이 없다")
    codes = [m.code for m in members]
    if len(set(codes)) != len(codes):
        raise IndexMembershipError("CORRUPT", f"{period} 스냅샷에 같은 종목코드가 두 번 있다")
    members.sort(key=lambda m: (order.index(m.index), m.code))
    return date.fromisoformat(period), newest, snapshot_sha, tuple(members)


def load_index_membership(
    canonical_root: str | Path, as_of_ns: int, *, verify: str = "sha256"
) -> IndexMembership:
    """lake ``canonical`` 루트(``data/lake/canonical``)에서 ``as_of_ns`` 기준 최신 구성종목 스냅샷을 읽는다.

    한 스냅샷의 간선은 모두 한 날짜(= 한 해 파티션)에 있다 — as_of 의 해 파티션을 먼저 읽고, 거기 ``as_of_ns`` 까지 받은
    스냅샷이 없을 때만 전 해 파티션을 읽는다(1월 초). 그 둘에도 없으면 ``NO_SNAPSHOT``.
    """
    root = str(canonical_root)
    year = kst_date(as_of_ns).year
    missing: IndexMembershipError | None = None
    for period in (f"{year}-01-01", f"{year - 1}-12-31"):
        partition = partition_of(period)
        if stockcore.lake_current_generation(root, DATASET, partition) is None:
            continue
        read = stockcore.lake_read_rows(root, DATASET, partition, verify=verify)
        if read["quarantined"]:
            raise IndexMembershipError(
                "QUARANTINED", f"{DATASET}/{partition} 에 격리된 파일이 있다"
            )
        try:
            as_of, received, snapshot_sha, members = membership_from_rows(read["rows"], as_of_ns)
        except IndexMembershipError as exc:
            if exc.cause != "NO_SNAPSHOT":
                raise
            missing = exc
            continue
        tag = f"{SOURCE_ID}:"
        day = f":{as_of.isoformat()}:"
        return IndexMembership(
            as_of=as_of,
            received_ns=received,
            snapshot_sha256=snapshot_sha,
            members=members,
            generations={partition: int(read["generation"])},
            source_revisions=tuple(
                sorted(r for r in set(read["source_revisions"]) if r.startswith(tag) and day in r)
            ),
        )
    raise missing or IndexMembershipError(
        "NO_SNAPSHOT",
        f"{DATASET}/{partition_of(f'{year}-01-01')} · 전 해 파티션이 커밋되지 않았다 — collect_kr_index_membership 먼저",
    )


__all__ = [
    "DATASET",
    "IndexMember",
    "IndexMembership",
    "IndexMembershipError",
    "load_index_membership",
    "membership_from_rows",
    "partition_of",
]
