"""`relations.v1` 행 dict 부품 + 커밋 전 병합(첫 수신 · 재진술 = 다음 revision) — DAT-24 관계 간선 수집기 공통.

열 규칙의 정본은 `rust/stock-domain/src/canonical.rs` (`validate_relation_row` · 논리 키 · supersedes 계보)이고 lake
커밋 경계에서 다시 검사한다. 여기서 정하는 것은 표기뿐이다:

* ``edge_id`` = ``<source_id>:<source_edge_id 의 sha256 앞 24자>:<revision>`` — 원천 간선 식별에 쉼표·공백이 섞여도
  같은 모양이고, 같은 원천 식별은 늘 같은 id 다.
* ``attrs_json`` = 키 정렬·공백 없는 UTF-8 JSON(``ensure_ascii=False``), ``attrs_sha256`` = 그 바이트의 sha256 hex.
* ``weight_raw``·``weight_scale`` = 원문 수의 정확 십진(:func:`exact_decimal`) — 부동소수로 옮기지 않는다.

병합(:func:`merge_relations`): 같은 논리 간선(``source_id``, ``source_edge_id``, ``relation_kind``)의 최신 revision 과
내용(가중치 · attrs · 판정된 노드 id)이 같으면 재관측(버림), 다르면 다음 revision(``supersedes`` = 직전 ``edge_id``)을
덧붙인다. 커밋된 행은 고치지 않는다.
"""

from __future__ import annotations

import hashlib
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from decimal import Decimal, InvalidOperation
from typing import Any

from .events import canonical_json

RELATION_KINDS = frozenset({"CUSTOMER", "SUPPLIER", "PARTNER", "COMPETITOR", "STAKE", "OTHER"})
#: `stock_domain::numeric::MAX_SCALE` 와 같은 상한(자릿수가 더 많은 원문은 사유와 함께 버린다).
MAX_SCALE = 18
CONTENT_COLUMNS = (
    "weight_raw",
    "weight_scale",
    "attrs_sha256",
    "src_instrument_id",
    "dst_instrument_id",
    "source_relation_kind",
)


def exact_decimal(value: Any) -> tuple[int, int] | None:
    """원문 수 → ``(raw, scale)``. 빈 값·비유한·자릿수 초과·Int64 밖 = None(호출자가 사유를 남긴다)."""
    if value is None or isinstance(value, bool):
        return None
    text = str(value).strip()
    if not text:
        return None
    try:
        number = Decimal(text)
    except InvalidOperation:
        return None
    if not number.is_finite():
        return None
    number = number.normalize()
    _sign, _digits, exponent = number.as_tuple()
    scale = max(0, -int(exponent))
    if scale > MAX_SCALE:
        return None
    raw = int(number.scaleb(scale))
    if not -(2**63) <= raw < 2**63:
        return None
    return raw, scale


#: 같은 attrs 의 (JSON, sha256) 한 벌 — 한 릴리스의 수십만 간선이 같은 attrs 를 가질 때 문자열을 행마다 새로 들지 않는다.
_ATTRS: dict[str, tuple[str, str]] = {}
_ATTRS_MAX = 4096


def _attrs_pair(encoded: str) -> tuple[str, str]:
    pair = _ATTRS.get(encoded)
    if pair is None:
        if len(_ATTRS) >= _ATTRS_MAX:
            _ATTRS.clear()
        pair = (encoded, hashlib.sha256(encoded.encode("utf-8")).hexdigest())
        _ATTRS[encoded] = pair
    return pair


def edge_id_of(source_id: str, source_edge_id: str, revision: int) -> str:
    digest = hashlib.sha256(source_edge_id.encode("utf-8")).hexdigest()[:24]
    return f"{source_id}:{digest}:{revision}"


def relation_row(
    *,
    source_id: str,
    source_edge_id: str,
    relation_kind: str,
    source_relation_kind: str | None,
    src_node: str,
    dst_node: str,
    period: str,
    attrs: Mapping[str, Any],
    ingested_at_ns: int,
    available_at_ns: int,
    src_instrument_id: str | None = None,
    dst_instrument_id: str | None = None,
    weight: tuple[int, int] | None = None,
    occurred_at_ns: int | None = None,
    quality: str = "HEALTHY",
) -> dict[str, Any]:
    """revision 0 행(가용 = 정확한 순간 — 원천·릴리스 공개 시각). 재진술은 :func:`merge_relations` 가 올린다."""
    if relation_kind not in RELATION_KINDS:
        raise ValueError(f"relation_kind {relation_kind!r} 은 여섯 가지 밖이다")
    encoded, digest = _attrs_pair(canonical_json(attrs))
    return {
        "edge_id": edge_id_of(source_id, source_edge_id, 0),
        "source_id": source_id,
        "source_edge_id": source_edge_id,
        "relation_kind": relation_kind,
        "source_relation_kind": source_relation_kind,
        "src_node": src_node,
        "src_instrument_id": src_instrument_id,
        "dst_node": dst_node,
        "dst_instrument_id": dst_instrument_id,
        "period": period,
        "weight_raw": weight[0] if weight else None,
        "weight_scale": weight[1] if weight else None,
        "occurred_at_ns": occurred_at_ns,
        "available_at_ns": int(available_at_ns),
        "available_date": None,
        "availability_policy": "EXACT",
        "ingested_at_ns": int(ingested_at_ns),
        "revision": 0,
        "supersedes": None,
        "attrs_json": encoded,
        "attrs_sha256": digest,
        "quality": quality,
    }


def node(namespace: str, identifier: str) -> str:
    """``<ns>:<id>`` — 식별자 안의 줄바꿈·탭은 공백 하나로(제어 문자는 lake 가 거부한다)."""
    cleaned = " ".join(str(identifier).split())
    if not cleaned:
        raise ValueError(f"{namespace}: 빈 식별자")
    return f"{namespace}:{cleaned}"


def identity(row: Mapping[str, Any]) -> tuple[str, str, str]:
    return row["source_id"], row["source_edge_id"], row["relation_kind"]


@dataclass
class MergedRelations:
    snapshot: list[dict[str, Any]] = field(default_factory=list)
    added: list[dict[str, Any]] = field(default_factory=list)
    reobserved: int = 0
    revised: int = 0


def merge_relations(
    existing: Iterable[Mapping[str, Any]], incoming: Iterable[Mapping[str, Any]]
) -> MergedRelations:
    """커밋된 행 + 이번 행 → 다음 generation 스냅샷(정렬 = 원천·간선·revision). 커밋된 행은 그대로."""
    out = MergedRelations(snapshot=[dict(row) for row in existing])
    latest: dict[tuple[str, str, str], dict[str, Any]] = {}
    for row in out.snapshot:
        key = identity(row)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    for candidate in incoming:
        key = identity(candidate)
        previous = latest.get(key)
        if previous is None:
            # 새 간선은 들어온 dict 그대로(이번 커밋을 위해 만든 행 — 수십만 간선을 한 벌 더 복사하지 않는다).
            row = candidate if isinstance(candidate, dict) else dict(candidate)
        elif all(previous[c] == candidate[c] for c in CONTENT_COLUMNS):
            out.reobserved += 1
            continue
        else:
            revision = int(previous["revision"]) + 1
            row = {
                **candidate,
                "revision": revision,
                "supersedes": previous["edge_id"],
                "edge_id": edge_id_of(key[0], key[1], revision),
            }
            out.revised += 1
        out.snapshot.append(row)
        out.added.append(row)
        latest[key] = row
    out.snapshot.sort(key=lambda r: (r["source_edge_id"], r["relation_kind"], r["revision"]))
    return out


__all__ = [
    "CONTENT_COLUMNS",
    "MAX_SCALE",
    "RELATION_KINDS",
    "MergedRelations",
    "edge_id_of",
    "exact_decimal",
    "identity",
    "merge_relations",
    "node",
    "relation_row",
]
