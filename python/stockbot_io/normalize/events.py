"""`events.v1` 행 dict 공용 부품 + 커밋 전 병합(첫 수신 · 정정 = 다음 revision) — DAT-24 KR 이벤트 수집기.

열 규칙의 정본은 `rust/stock-domain/src/canonical.rs` (`validate_event_row` · IN-0053 dedup · supersedes 계보)이고
lake 커밋 경계에서 다시 검사한다. 여기서 정하는 것은 표기뿐이다:

* ``event_id`` = ``<source_id>:<source_event_id>:<event_kind>:<revision>`` (SEC 수집기와 같은 모양).
* ``payload_json`` = 키 정렬·공백 없는 UTF-8 JSON(``ensure_ascii=False`` — 한글 필드를 그대로), ``payload_sha256`` = 그
  바이트의 sha256 hex.
* 시각 셋: 원천이 날짜만 주면 ``available_at_ns`` = None · ``available_date`` · ``NEXT_SESSION``(자정 위장 금지,
  DAT-11), 수신 시각이 곧 알 수 있게 된 시각이면 ``EXACT``.

병합(:func:`merge_events`): 같은 원천 식별(``source_id``, ``source_event_id``, ``event_kind``)의 최신 revision 과 payload 가
같으면 재관측(버림), 다르면 **다음 revision** 행(``supersedes`` = 직전 ``event_id``)을 덧붙인다 — 커밋된 행은 고치지
않는다. 단 ``regresses(직전, 새것)`` 가 참이면(예: 세부가 왔던 사건에 세부 없는 응답) 정정이 아니라 일시 결손이라 쓰지
않고 사유만 남긴다.
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field
from typing import Any

#: 정규 이벤트 행의 열(`events_schema` 16열).
EVENT_COLUMNS = (
    "event_id",
    "instrument_id",
    "source_id",
    "source_event_id",
    "event_kind",
    "source_event_kind",
    "occurred_at_ns",
    "available_at_ns",
    "available_date",
    "availability_policy",
    "ingested_at_ns",
    "revision",
    "supersedes",
    "payload_json",
    "payload_sha256",
    "quality",
)


def canonical_json(payload: Mapping[str, Any]) -> str:
    return json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def event_id_of(source_id: str, source_event_id: str, event_kind: str, revision: int) -> str:
    return f"{source_id}:{source_event_id}:{event_kind}:{revision}"


def event_row(
    *,
    source_id: str,
    source_event_id: str,
    event_kind: str,
    source_event_kind: str | None,
    instrument_id: str,
    payload: Mapping[str, Any],
    ingested_at_ns: int,
    available_at_ns: int | None = None,
    available_date: str | None = None,
    occurred_at_ns: int | None = None,
    quality: str = "HEALTHY",
) -> dict[str, Any]:
    """revision 0 행. 정정은 :func:`merge_events` 가 커밋된 이력을 보고 revision 을 올린다."""
    if (available_at_ns is None) == (available_date is None):
        raise ValueError("available_at_ns(EXACT) 와 available_date(NEXT_SESSION) 중 하나만")
    encoded = canonical_json(payload)
    return {
        "event_id": event_id_of(source_id, source_event_id, event_kind, 0),
        "instrument_id": instrument_id,
        "source_id": source_id,
        "source_event_id": source_event_id,
        "event_kind": event_kind,
        "source_event_kind": source_event_kind,
        "occurred_at_ns": occurred_at_ns,
        "available_at_ns": available_at_ns,
        "available_date": available_date,
        "availability_policy": "EXACT" if available_at_ns is not None else "NEXT_SESSION",
        "ingested_at_ns": int(ingested_at_ns),
        "revision": 0,
        "supersedes": None,
        "payload_json": encoded,
        "payload_sha256": hashlib.sha256(encoded.encode("utf-8")).hexdigest(),
        "quality": quality,
    }


def identity(row: Mapping[str, Any]) -> tuple[str, str, str]:
    return row["source_id"], row["source_event_id"], row["event_kind"]


@dataclass
class MergedEvents:
    snapshot: list[dict[str, Any]] = field(default_factory=list)
    added: list[dict[str, Any]] = field(default_factory=list)
    reobserved: int = 0
    revised: list[str] = field(default_factory=list)
    held: list[str] = field(default_factory=list)


def merge_events(
    existing: Iterable[Mapping[str, Any]],
    incoming: Iterable[Mapping[str, Any]],
    *,
    regresses: Callable[[Mapping[str, Any], Mapping[str, Any]], bool] = lambda _old, _new: False,
) -> MergedEvents:
    """커밋된 행 + 이번 행 → 다음 generation 스냅샷(정렬 = 가용 날짜·식별). 커밋된 행은 그대로 둔다."""
    out = MergedEvents(snapshot=[dict(row) for row in existing])
    latest: dict[tuple[str, str, str], dict[str, Any]] = {}
    for row in out.snapshot:
        key = identity(row)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    for candidate in incoming:
        key = identity(candidate)
        previous = latest.get(key)
        if previous is None:
            row = dict(candidate)
        elif previous["payload_sha256"] == candidate["payload_sha256"]:
            out.reobserved += 1
            continue
        elif regresses(previous, candidate):
            out.held.append(f"{previous['event_id']}: 새 응답이 덜 온전하다 — 커밋된 판본 유지")
            continue
        else:
            revision = int(previous["revision"]) + 1
            row = {
                **candidate,
                "revision": revision,
                "supersedes": previous["event_id"],
                "event_id": event_id_of(*key, revision),
            }
            out.revised.append(row["event_id"])
        out.snapshot.append(row)
        out.added.append(row)
        latest[key] = row
    out.snapshot.sort(
        key=lambda row: (
            row["available_date"] or "",
            row["available_at_ns"] or 0,
            *identity(row),
            row["revision"],
        )
    )
    return out


__all__ = [
    "EVENT_COLUMNS",
    "MergedEvents",
    "canonical_json",
    "event_id_of",
    "event_row",
    "identity",
    "merge_events",
]
