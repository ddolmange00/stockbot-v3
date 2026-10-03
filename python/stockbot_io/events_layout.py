"""``events.v1`` 파티션 배치(DAT-24c) — 원천 계열 하위 파티션의 Python 쪽 한 곳.

배치 규칙은 Rust 가 소유한다(`stock_domain::lake::events_partition`, ``arrow.events`` 계약 항목):

    lake/canonical/events/market=<KR|US|GLOBAL>/source=<원천 계열>/period=<YYYY>

* 원천 계열 = ``source_id`` — 한 덤프가 여러 독립 피드를 싣는 원천(``luxalgo_mt``)만 ``<source_id>_<event_kind 소문자>``
  (``EVENTS_PER_KIND_SOURCES``). 한 수집기의 커밋이 다른 원천의 그해 행을 다시 쓰지 않는다(옛 배치 ``market/period`` 는
  13F 처럼 원천이 커질수록 매 실행이 시장·해 전체를 읽고 다시 썼다).
* 기간 = 가용 날짜(``available_date``, 없으면 ``available_at_ns`` 의 UTC 날짜)의 해 — 바뀌지 않았다.

이 모듈은 행 → 파티션(바인딩 호출 하나), 커밋된 파티션 찾기(디렉터리 이름만), 옛 배치 이관 상태 확인만 한다. 이관은
:mod:`stockbot_io.jobs.migrate_events_layout` 이 하고, 이관 전에는 events 를 쓰거나 읽는 job 이 멈춘다
(:func:`require_migrated`) — 새 배치에 옛 행이 없는 채로 병합하면 이미 있는 사건이 revision 0 으로 다시 들어간다.
"""

from __future__ import annotations

import json
from collections.abc import Iterable, Mapping
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import stockcore

from .fsio import atomic_write_json

DATASET = "events"
#: 이관 기록(데이터셋 디렉터리 바로 아래 파일 — 파티션이 아니라 lake 가 걷지 않는다).
MIGRATION_RECORD = "_layout_migration.v1.json"
MIGRATION_SCHEMA = "events_layout_migration.v1"
#: 이관이 새 파티션 계보에 남기는 줄의 머리.
MIGRATION_MARKER = "events_layout_migration:v1"


class LayoutPending(RuntimeError):
    """옛 배치(``market/period``) 파티션이 이관되지 않았거나 이관 뒤 다시 커졌다."""


def availability_day(row: Mapping[str, Any]) -> str:
    """파티션 기간 축 — 날짜만 원천이면 ``available_date``, 아니면 ``available_at_ns`` 의 UTC 날짜."""
    if row.get("available_date"):
        return str(row["available_date"])
    return (
        datetime.fromtimestamp(int(row["available_at_ns"]) / 1_000_000_000, UTC).date().isoformat()
    )


def market_of(row: Mapping[str, Any]) -> str | None:
    """``KR-…``/``US-…`` 영구 id 의 시장, 종목 없는 시장 전체 공지 = ``None``(→ ``market=GLOBAL``)."""
    instrument = row.get("instrument_id")
    return str(instrument)[:2] if instrument else None


def partition_of(row: Mapping[str, Any]) -> str:
    """행 하나의 파티션(dataset 아래 상대 경로). 규칙은 Rust 바인딩 하나 — 여기서 문자열을 짓지 않는다."""
    return stockcore.canonical_partition(
        DATASET,
        availability_day(row),
        market=market_of(row),
        source_id=row["source_id"],
        event_kind=row["event_kind"],
    )


def group_by_partition(rows: Iterable[Mapping[str, Any]]) -> dict[str, list[dict[str, Any]]]:
    groups: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        groups.setdefault(partition_of(row), []).append(dict(row))
    return groups


def _segments(path: Path, key: str) -> list[Path]:
    if not path.is_dir():
        return []
    return sorted(c for c in path.iterdir() if c.is_dir() and c.name.startswith(f"{key}="))


def committed_partitions(
    lake_root: Path, *, market: str | None = None, families: Iterable[str] | None = None
) -> list[str]:
    """``market=*/source=*/period=*`` 중 커밋된 generation 이 있는 파티션(오름차순).

    ``families`` = 원천 계열 이름(정확히 같은 것만 — 단일 피드 원천은 ``source_id`` 그대로).
    """
    base = Path(lake_root) / DATASET
    wanted = None if families is None else set(families)
    out: list[str] = []
    markets = [base / f"market={market}"] if market else _segments(base, "market")
    for market_dir in markets:
        for source_dir in _segments(market_dir, "source"):
            if wanted is not None and source_dir.name.removeprefix("source=") not in wanted:
                continue
            for period_dir in _segments(source_dir, "period"):
                partition = f"{market_dir.name}/{source_dir.name}/{period_dir.name}"
                if (
                    stockcore.lake_current_generation(str(lake_root), DATASET, partition)
                    is not None
                ):
                    out.append(partition)
    return out


def legacy_partitions(lake_root: Path) -> dict[str, int]:
    """옛 배치 ``market=<M>/period=<YYYY>`` 중 커밋된 것 → 현재 generation."""
    base = Path(lake_root) / DATASET
    out: dict[str, int] = {}
    for market_dir in _segments(base, "market"):
        for period_dir in _segments(market_dir, "period"):
            partition = f"{market_dir.name}/{period_dir.name}"
            current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
            if current is not None:
                out[partition] = int(current)
    return out


def record_path(lake_root: Path) -> Path:
    return Path(lake_root) / DATASET / MIGRATION_RECORD


def read_record(lake_root: Path) -> dict[str, Any]:
    path = record_path(lake_root)
    if not path.is_file():
        return {"schema": MIGRATION_SCHEMA, "legacy": {}}
    doc = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(doc, dict) or doc.get("schema") != MIGRATION_SCHEMA:
        raise LayoutPending(
            f"{path}: {MIGRATION_SCHEMA} 기록이 아니다 — 손으로 고치지 말고 이관 도구를 다시 돌린다"
        )
    doc.setdefault("legacy", {})
    return doc


def write_record(lake_root: Path, doc: Mapping[str, Any]) -> None:
    """같은 폴더 임시 파일 → fsync → 이름 바꿈(중간 상태가 남지 않는다)."""
    atomic_write_json(record_path(lake_root), dict(doc))


def pending_legacy(lake_root: Path) -> dict[str, tuple[int, int | None]]:
    """이관이 필요한 옛 파티션 → (현재 generation, 기록된 generation 또는 None)."""
    legacy = legacy_partitions(lake_root)
    if not legacy:
        return {}
    done = read_record(lake_root)["legacy"]
    out: dict[str, tuple[int, int | None]] = {}
    for partition, generation in legacy.items():
        recorded = done.get(partition, {}).get("generation")
        if recorded != generation:
            out[partition] = (generation, recorded)
    return out


def require_binding() -> None:
    """설치된 ``stockcore`` 가 원천 계열 배치를 안다 — DAT-24c 이전 바이너리면 :class:`LayoutPending`(재설치 안내)."""
    try:
        stockcore.canonical_partition(
            DATASET, "2026-01-01", market="KR", source_id="probe", event_kind="PROBE"
        )
    except TypeError:
        raise LayoutPending(
            "설치된 stockcore 가 DAT-24c 이전이다(events 파티션에 source_id 없음) — stock-py 재설치 뒤 실행"
        ) from None


def require_migrated(lake_root: Path) -> None:
    """events 를 쓰거나 읽기 전에 — 바인딩이 옛것이거나 옛 배치에 이관되지 않은 generation 이 있으면
    :class:`LayoutPending`."""
    require_binding()
    pending = pending_legacy(lake_root)
    if pending:
        listed = ", ".join(
            f"{p} gen {g} (기록 {r if r is not None else '없음'})"
            for p, (g, r) in sorted(pending.items())
        )
        raise LayoutPending(
            f"events 옛 배치(market/period) 이관 필요 — {listed}. "
            "python -m stockbot_io.jobs.migrate_events_layout --lake-root <canonical> --commit"
        )


def migration_marker(legacy_partition: str, generation: int) -> str:
    return f"{MIGRATION_MARKER}:{legacy_partition}@gen{generation}"


__all__ = [
    "DATASET",
    "MIGRATION_MARKER",
    "MIGRATION_RECORD",
    "MIGRATION_SCHEMA",
    "LayoutPending",
    "availability_day",
    "committed_partitions",
    "group_by_partition",
    "legacy_partitions",
    "market_of",
    "migration_marker",
    "partition_of",
    "pending_legacy",
    "read_record",
    "record_path",
    "require_binding",
    "require_migrated",
    "write_record",
]
