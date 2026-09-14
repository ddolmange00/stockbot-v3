"""전략 제안 계약(``strategy_proposal.v1``) — 외부 자료에서 뽑은 매매 전략 후보 1건.

대표님 2026-08-05: *"매매 방식이나 전략이 엄청 자세하게 있더라 … 로컬이 읽어서 나한테 전략 신설
요청하게."* 역할 분담이 이 계약의 형태를 결정한다.

* **로컬 LLM = 읽기·추출까지**. 여기 저장되는 것은 "문서가 이렇게 말했다"는 **제안 기록**이지
  가동되는 전략이 아니다. 이 파일을 읽어 엔진·검색식·playbook 을 신설하는 경로는 **없다**
  (기계 강제 = ``tests/unit/test_strategy_proposal_no_auto_injection.py``).
* **owner = 채택 판정**. ``status`` 는 PROPOSED → ADOPTED(구현 요청) | REJECTED(사유 필수) 로만
  움직이며, ADOPTED 도 "구현됨"이 아니라 "구현해 달라고 표시됨"이다.
* **Claude = 채택분 정식 구현**. 카탈로그 등재는 사람이 검수한 코드 변경으로만 일어난다.

``catalog`` 는 기존 카탈로그(엔진·검색식·playbook)와의 자동 대조 결과다. 기계 판정이 **신규 쪽으로
보수적**인 이유는 비용 비대칭이다 — 이미 있는 것을 신규로 잘못 올리면 사람이 5초 보고 넘기지만,
새 아이디어를 EXISTS 로 잘못 묻으면 그 아이디어는 영영 보이지 않는다.
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

STRATEGY_PROPOSAL_SCHEMA_VERSION = "strategy_proposal.v1"

# 카탈로그 대조 판정. 신규성 순서(NOVEL 이 가장 신규) — LLM 보정은 이 순서를 **신규 방향으로만**
# 움직일 수 있다(:func:`more_novel`).
CATALOG_VERDICT_EXISTS = "EXISTS"    # 이미 있음(엔진/검색식/playbook 지목)
CATALOG_VERDICT_VARIANT = "VARIANT"  # 변형(가장 가까운 것 + 차이)
CATALOG_VERDICT_NOVEL = "NOVEL"      # 겹치는 축 없음
CATALOG_VERDICTS = (CATALOG_VERDICT_EXISTS, CATALOG_VERDICT_VARIANT, CATALOG_VERDICT_NOVEL)
_NOVELTY_ORDER = {CATALOG_VERDICT_EXISTS: 0, CATALOG_VERDICT_VARIANT: 1, CATALOG_VERDICT_NOVEL: 2}

PROPOSAL_STATUS_PROPOSED = "PROPOSED"
PROPOSAL_STATUS_ADOPTED = "ADOPTED"
PROPOSAL_STATUS_REJECTED = "REJECTED"
PROPOSAL_STATUS_DUPLICATE = "DUPLICATE"
PROPOSAL_STATUSES = frozenset({
    PROPOSAL_STATUS_PROPOSED, PROPOSAL_STATUS_ADOPTED,
    PROPOSAL_STATUS_REJECTED, PROPOSAL_STATUS_DUPLICATE,
})
# owner 가 화면에서 낼 수 있는 결정(PROPOSED·DUPLICATE 는 기계가 붙이는 상태라 제외).
PROPOSAL_DECISIONS = frozenset({PROPOSAL_STATUS_ADOPTED, PROPOSAL_STATUS_REJECTED})

SOURCE_EXCERPT_MAX_CHARS = 500
_TEXT_MAX = 600
_MAX_REQUIRED_DATA = 8


class StrategyProposalContractError(ValueError):
    """계약 위반(필수 필드 부재·어휘 위반)."""


def more_novel(left: str, right: str) -> str:
    """두 판정 중 **더 신규 쪽**을 고른다(LLM 보정의 유일한 허용 방향).

    LLM 이 단독으로 EXISTS 를 만들 수 없게 하는 지점이다 — 그 방향의 오류는 새 아이디어를 조용히
    묻고(사람은 카드에서 그것을 영영 못 본다), 반대 방향의 오류는 사람이 한 번 보고 넘기면 끝이다.
    """
    if left not in _NOVELTY_ORDER or right not in _NOVELTY_ORDER:
        raise StrategyProposalContractError(f"unknown verdict: {left!r} / {right!r}")
    return left if _NOVELTY_ORDER[left] >= _NOVELTY_ORDER[right] else right


def _req_str(raw: Any, name: str, *, limit: int = _TEXT_MAX) -> str:
    if not isinstance(raw, str) or not raw.strip():
        raise StrategyProposalContractError(f"{name} must be a non-empty string")
    return raw.strip()[:limit]


def _opt_str(raw: Any, name: str, *, limit: int = _TEXT_MAX) -> str | None:
    if raw is None:
        return None
    if not isinstance(raw, str):
        raise StrategyProposalContractError(f"{name} must be a string or null")
    text = raw.strip()
    return text[:limit] if text else None


def _str_tuple(raw: Any, name: str, *, limit: int, item_limit: int = 120) -> tuple[str, ...]:
    if raw is None:
        return ()
    if not isinstance(raw, (list, tuple)):
        raise StrategyProposalContractError(f"{name} must be an array")
    return tuple(
        item.strip()[:item_limit]
        for item in raw
        if isinstance(item, str) and item.strip()
    )[:limit]


@dataclass(frozen=True)
class CatalogMatch:
    """기존 카탈로그와의 대조 결과. 기계 판정과 LLM 보정을 **분리 보관**한다(감사 가능성)."""

    verdict: str                       # 최종 판정(기계·LLM 중 더 신규 쪽)
    machine_verdict: str               # 기계 키워드 판정 원본
    matched_by: tuple[str, ...] = ()   # 겹친 개념 축(키) — 기계 매칭의 근거
    matched_terms: tuple[str, ...] = ()  # 실제로 문서에서 걸린 문자열
    catalog_refs: tuple[str, ...] = ()   # 지목된 엔진명·검색식 태그·playbook
    difference_note: str | None = None   # VARIANT/NOVEL 사유(무엇이 안 겹쳤나)
    llm_note: str | None = None          # LLM 보조 대조 의견(보정 방향 포함·원문 요약)

    def __post_init__(self) -> None:
        for value, field_name in ((self.verdict, "verdict"),
                                  (self.machine_verdict, "machine_verdict")):
            if value not in CATALOG_VERDICTS:
                raise StrategyProposalContractError(
                    f"{field_name} must be one of {CATALOG_VERDICTS}: {value!r}"
                )
        # 최종 판정이 기계 판정보다 **덜 신규**면 LLM 이 단독으로 아이디어를 묻은 것이다.
        if more_novel(self.verdict, self.machine_verdict) != self.verdict:
            raise StrategyProposalContractError(
                "verdict must never be less novel than machine_verdict "
                f"({self.verdict} < {self.machine_verdict})"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "verdict": self.verdict,
            "machine_verdict": self.machine_verdict,
            "matched_by": list(self.matched_by),
            "matched_terms": list(self.matched_terms),
            "catalog_refs": list(self.catalog_refs),
            "difference_note": self.difference_note,
            "llm_note": self.llm_note,
        }

    @classmethod
    def from_dict(cls, raw: Any) -> CatalogMatch:
        if not isinstance(raw, dict):
            raise StrategyProposalContractError("catalog must be an object")
        return cls(
            verdict=_req_str(raw.get("verdict"), "catalog.verdict", limit=16),
            machine_verdict=_req_str(
                raw.get("machine_verdict"), "catalog.machine_verdict", limit=16,
            ),
            matched_by=_str_tuple(raw.get("matched_by"), "catalog.matched_by", limit=16),
            matched_terms=_str_tuple(raw.get("matched_terms"), "catalog.matched_terms", limit=32),
            catalog_refs=_str_tuple(raw.get("catalog_refs"), "catalog.catalog_refs", limit=24),
            difference_note=_opt_str(raw.get("difference_note"), "catalog.difference_note"),
            llm_note=_opt_str(raw.get("llm_note"), "catalog.llm_note"),
        )


@dataclass(frozen=True)
class StrategyProposal:
    """문서 1건에서 뽑은 전략 후보 1개. 저장 = ``strategy_proposals/<proposal_id>.json``."""

    proposal_id: str          # sha256(원문해시|순번|전략명) — 같은 문서 재처리 시 같은 id
    name: str                 # 추출된 전략명(문서 어휘 그대로)
    source_file: str
    source_file_sha256: str
    extracted_at: str
    entry_logic: str | None = None
    exit_logic: str | None = None
    rationale: str | None = None
    required_data: tuple[str, ...] = ()
    source_excerpt: str | None = None     # 근거 원문 인용(≤500자 — 사람이 원문 대조)
    model: str | None = None
    catalog: CatalogMatch | None = None
    catalog_blank_reason: str | None = None
    status: str = PROPOSAL_STATUS_PROPOSED
    decided_at: str | None = None
    decided_by: str | None = None
    decision_reason: str | None = None
    schema_version: str = STRATEGY_PROPOSAL_SCHEMA_VERSION

    def __post_init__(self) -> None:
        if not self.proposal_id.strip():
            raise StrategyProposalContractError("proposal_id must be a non-empty string")
        if not self.name.strip():
            raise StrategyProposalContractError("name must be a non-empty string")
        if self.status not in PROPOSAL_STATUSES:
            raise StrategyProposalContractError(
                f"status must be one of {sorted(PROPOSAL_STATUSES)}: {self.status!r}"
            )
        # 기각은 사유가 있어야 기록이다 — 사유 없는 기각은 나중에 "왜 버렸지"를 답하지 못한다.
        if self.status == PROPOSAL_STATUS_REJECTED and not (self.decision_reason or "").strip():
            raise StrategyProposalContractError("REJECTED requires a decision_reason")
        if self.status in PROPOSAL_DECISIONS and not (self.decided_at or "").strip():
            raise StrategyProposalContractError(f"{self.status} requires decided_at")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "proposal_id": self.proposal_id,
            "name": self.name,
            "source_file": self.source_file,
            "source_file_sha256": self.source_file_sha256,
            "extracted_at": self.extracted_at,
            "entry_logic": self.entry_logic,
            "exit_logic": self.exit_logic,
            "rationale": self.rationale,
            "required_data": list(self.required_data),
            "source_excerpt": self.source_excerpt,
            "model": self.model,
            "catalog": None if self.catalog is None else self.catalog.to_dict(),
            "catalog_blank_reason": self.catalog_blank_reason,
            "status": self.status,
            "decided_at": self.decided_at,
            "decided_by": self.decided_by,
            "decision_reason": self.decision_reason,
        }


def parse_strategy_proposal(raw: Any) -> StrategyProposal:
    """저장 문서 → :class:`StrategyProposal`. 스키마 위반은 계약 오류."""
    if not isinstance(raw, dict):
        raise StrategyProposalContractError("strategy proposal document must be an object")
    if raw.get("schema_version") != STRATEGY_PROPOSAL_SCHEMA_VERSION:
        raise StrategyProposalContractError(
            f"unsupported strategy proposal schema: {raw.get('schema_version')!r}"
        )
    catalog_raw = raw.get("catalog")
    return StrategyProposal(
        proposal_id=_req_str(raw.get("proposal_id"), "proposal_id", limit=64),
        name=_req_str(raw.get("name"), "name", limit=160),
        source_file=_req_str(raw.get("source_file"), "source_file", limit=300),
        source_file_sha256=_req_str(raw.get("source_file_sha256"), "source_file_sha256", limit=64),
        extracted_at=_req_str(raw.get("extracted_at"), "extracted_at", limit=64),
        entry_logic=_opt_str(raw.get("entry_logic"), "entry_logic"),
        exit_logic=_opt_str(raw.get("exit_logic"), "exit_logic"),
        rationale=_opt_str(raw.get("rationale"), "rationale"),
        required_data=_str_tuple(raw.get("required_data"), "required_data", limit=_MAX_REQUIRED_DATA),
        source_excerpt=_opt_str(
            raw.get("source_excerpt"), "source_excerpt", limit=SOURCE_EXCERPT_MAX_CHARS,
        ),
        model=_opt_str(raw.get("model"), "model", limit=64),
        catalog=None if catalog_raw is None else CatalogMatch.from_dict(catalog_raw),
        catalog_blank_reason=_opt_str(raw.get("catalog_blank_reason"), "catalog_blank_reason"),
        status=_req_str(raw.get("status"), "status", limit=16),
        decided_at=_opt_str(raw.get("decided_at"), "decided_at", limit=64),
        decided_by=_opt_str(raw.get("decided_by"), "decided_by", limit=64),
        decision_reason=_opt_str(raw.get("decision_reason"), "decision_reason"),
    )


__all__ = [
    "CATALOG_VERDICTS",
    "CATALOG_VERDICT_EXISTS",
    "CATALOG_VERDICT_NOVEL",
    "CATALOG_VERDICT_VARIANT",
    "PROPOSAL_DECISIONS",
    "PROPOSAL_STATUSES",
    "PROPOSAL_STATUS_ADOPTED",
    "PROPOSAL_STATUS_DUPLICATE",
    "PROPOSAL_STATUS_PROPOSED",
    "PROPOSAL_STATUS_REJECTED",
    "SOURCE_EXCERPT_MAX_CHARS",
    "STRATEGY_PROPOSAL_SCHEMA_VERSION",
    "CatalogMatch",
    "StrategyProposal",
    "StrategyProposalContractError",
    "more_novel",
    "parse_strategy_proposal",
]
