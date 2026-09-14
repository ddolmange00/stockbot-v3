"""지식 항목 계약(``knowledge_item.v1``) — 봇이 축적하는 금융 지식 1건(KN-2).

owner 목적: *"자료들을 계속 학습하면서 로컬 AI의 금융 지식도 늘게 — 매매할 때 성숙해지게."*

**파인튜닝이 아니다.** 로컬 14b 를 학습시키는 것은 현실적이지 않으므로(장비·데이터·검증 비용), 대신
판단 시점에 관련 지식을 프롬프트에 넣는 RAG 방식이다. 그래서 이 계약이 저장하는 것은 가중치가
아니라 **읽을 수 있는 요약문**이고, 그 요약문은 이미 만들어 둔 산출물(리포트 요약·전략 제안)의
재사용이다 — 같은 문서를 두 번 읽지 않는다(재추출 0).

세 종류(kind)로만 나눈다 — 분류를 늘리는 순간 검색·주입·화면이 모두 갈라지므로 최소로 둔다.
  · ``SYMBOL_THESIS``  종목 1개에 대한 논지(증권사 리포트 요약 파생)
  · ``SECTOR_VIEW``    업종·섹터 관점(종목이 특정되지 않은 산업 자료)
  · ``STRATEGY_NOTE``  매매 기법·전략 서술(KN-1 제안 파생 — 채택 여부와 무관한 참고 지식)

**신뢰 등급**: 내용은 외부 문서에서 왔다. 등록 시점에 오염 검사(:mod:`stockbot.shared.utils.text_hygiene`)
를 통과한 것만 저장되고, 주입 시점에 한 번 더 확인한다. 그래도 이것은 **참고 자료이지 규칙이 아니다** —
advisor 프롬프트의 판단 규칙은 시스템 지시가 소유하고, 지식은 자료 블록 안에서만 산다.
"""
from __future__ import annotations

import hashlib
import re
from dataclasses import dataclass
from typing import Any

KNOWLEDGE_ITEM_SCHEMA_VERSION = "knowledge_item.v1"

KNOWLEDGE_KIND_SYMBOL_THESIS = "SYMBOL_THESIS"
KNOWLEDGE_KIND_SECTOR_VIEW = "SECTOR_VIEW"
KNOWLEDGE_KIND_STRATEGY_NOTE = "STRATEGY_NOTE"
KNOWLEDGE_KINDS: tuple[str, ...] = (
    KNOWLEDGE_KIND_SYMBOL_THESIS, KNOWLEDGE_KIND_SECTOR_VIEW, KNOWLEDGE_KIND_STRATEGY_NOTE,
)

CONTENT_MAX_CHARS = 2000
_TITLE_MAX = 200
_TAG_MAX = 8

_SYMBOL_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,15}$")
_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


class KnowledgeItemContractError(ValueError):
    """계약 위반(어휘·필수 필드·형식)."""


def _req_str(raw: Any, name: str, *, limit: int) -> str:
    if not isinstance(raw, str) or not raw.strip():
        raise KnowledgeItemContractError(f"{name} must be a non-empty string")
    return raw.strip()[:limit]


def _opt_str(raw: Any, name: str, *, limit: int) -> str | None:
    if raw is None:
        return None
    if not isinstance(raw, str):
        raise KnowledgeItemContractError(f"{name} must be a string or null")
    text = raw.strip()
    return text[:limit] if text else None


@dataclass(frozen=True)
class KnowledgeItem:
    """지식 1건. 저장 = ``data/knowledge/<kind>/<item_id>.json``."""

    item_id: str
    kind: str
    title: str
    content: str                      # 요약문(원문 아님 — 재배포 0 · 상한 CONTENT_MAX_CHARS)
    source: str                       # 출처 참조(리포트 파일 해시 · 전략 제안 id)
    registered_at: str                # 지식으로 편입된 시각(UTC ISO — 성장 시계열 재료)
    symbol: str | None = None
    sector: str | None = None
    published_date: str | None = None  # 원자료 발행일(YYYY-MM-DD · 신선도 축)
    source_file: str | None = None     # 사람이 원문을 찾을 이름
    tags: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if self.kind not in KNOWLEDGE_KINDS:
            raise KnowledgeItemContractError(
                f"kind must be one of {list(KNOWLEDGE_KINDS)}: {self.kind!r}"
            )
        if not self.item_id.strip():
            raise KnowledgeItemContractError("item_id must be a non-empty string")
        if len(self.content) > CONTENT_MAX_CHARS:
            raise KnowledgeItemContractError(
                f"content must be <= {CONTENT_MAX_CHARS} chars (got {len(self.content)})"
            )
        if self.symbol is not None and _SYMBOL_RE.match(self.symbol) is None:
            raise KnowledgeItemContractError(f"unsafe symbol: {self.symbol!r}")
        if self.published_date is not None and _DATE_RE.match(self.published_date) is None:
            raise KnowledgeItemContractError("published_date must be YYYY-MM-DD")
        # 종목 지식인데 종목이 없으면 검색이 영원히 못 찾는다(라벨-값 정합).
        if self.kind == KNOWLEDGE_KIND_SYMBOL_THESIS and not self.symbol:
            raise KnowledgeItemContractError("SYMBOL_THESIS requires a symbol")
        if self.kind == KNOWLEDGE_KIND_SECTOR_VIEW and not self.sector:
            raise KnowledgeItemContractError("SECTOR_VIEW requires a sector")

    @property
    def freshness_key(self) -> str:
        """정렬 키 — 발행일 우선, 없으면 등록 시각(값을 지어내지 않고 있는 것으로 정렬)."""
        return self.published_date or self.registered_at[:10]

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": KNOWLEDGE_ITEM_SCHEMA_VERSION,
            "item_id": self.item_id,
            "kind": self.kind,
            "title": self.title,
            "content": self.content,
            "source": self.source,
            "source_file": self.source_file,
            "registered_at": self.registered_at,
            "symbol": self.symbol,
            "sector": self.sector,
            "published_date": self.published_date,
            "tags": list(self.tags),
        }


def knowledge_item_id(kind: str, source: str, title: str) -> str:
    """결정적 id — 같은 출처·같은 제목이면 같은 파일(재처리해도 지식이 불어나지 않는다)."""
    return hashlib.sha256(f"{kind}|{source}|{title.strip()}".encode()).hexdigest()[:32]


def parse_knowledge_item(raw: Any) -> KnowledgeItem:
    """저장 문서 → :class:`KnowledgeItem`. 스키마 위반은 계약 오류."""
    if not isinstance(raw, dict):
        raise KnowledgeItemContractError("knowledge item document must be an object")
    if raw.get("schema_version") != KNOWLEDGE_ITEM_SCHEMA_VERSION:
        raise KnowledgeItemContractError(
            f"unsupported knowledge item schema: {raw.get('schema_version')!r}"
        )
    tags_raw = raw.get("tags") or []
    if not isinstance(tags_raw, (list, tuple)):
        raise KnowledgeItemContractError("tags must be an array")
    return KnowledgeItem(
        item_id=_req_str(raw.get("item_id"), "item_id", limit=64),
        kind=_req_str(raw.get("kind"), "kind", limit=32),
        title=_req_str(raw.get("title"), "title", limit=_TITLE_MAX),
        content=_req_str(raw.get("content"), "content", limit=CONTENT_MAX_CHARS),
        source=_req_str(raw.get("source"), "source", limit=128),
        registered_at=_req_str(raw.get("registered_at"), "registered_at", limit=64),
        symbol=_opt_str(raw.get("symbol"), "symbol", limit=32),
        sector=_opt_str(raw.get("sector"), "sector", limit=64),
        published_date=_opt_str(raw.get("published_date"), "published_date", limit=32),
        source_file=_opt_str(raw.get("source_file"), "source_file", limit=300),
        tags=tuple(str(tag).strip()[:32] for tag in tags_raw if str(tag).strip())[:_TAG_MAX],
    )


__all__ = [
    "CONTENT_MAX_CHARS",
    "KNOWLEDGE_ITEM_SCHEMA_VERSION",
    "KNOWLEDGE_KINDS",
    "KNOWLEDGE_KIND_SECTOR_VIEW",
    "KNOWLEDGE_KIND_STRATEGY_NOTE",
    "KNOWLEDGE_KIND_SYMBOL_THESIS",
    "KnowledgeItem",
    "KnowledgeItemContractError",
    "knowledge_item_id",
    "parse_knowledge_item",
]
