"""전략 제안 저장소(KN-1) — 목록 판독 + owner 결정 적용. 네트워크 0 · 주문 경로 0.

**단일 writer 규율 밖인 이유**(포트폴리오 목표 원장과 다른 점): 이 파일들은 원장이 아니라 **제안
기록**이고, 두 writer 가 **서로 다른 시점에 서로 다른 필드**를 만진다 — 워커는 새 제안 파일을
*생성만* 하고(파일명이 내용 해시라 같은 문서는 두 번 생기지 않는다), 데스크는 이미 있는 파일의
``status``/``decided_*`` 만 read-modify-write 한다. 겹치는 필드가 없어 TOCTOU 로 잃을 값이 없으므로
job 마커를 한 겹 더 두지 않는다(요청 → 워커 → 원장 3홉은 여기서 순수 비용이다).

결정은 **기록일 뿐 실행이 아니다**: ADOPTED 는 "구현해 달라고 표시됨"이고, 실제 전략 구현은 사람이
검수한 코드 변경으로만 일어난다(카탈로그 자동 주입 경로 0 — 기계 강제 =
``tests/unit/test_strategy_proposal_no_auto_injection.py``).
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.shared.contracts.strategy_proposal import (
    CATALOG_VERDICT_EXISTS,
    PROPOSAL_DECISIONS,
    PROPOSAL_STATUS_PROPOSED,
    PROPOSAL_STATUS_REJECTED,
    StrategyProposal,
    StrategyProposalContractError,
    parse_strategy_proposal,
)
from stockbot.shared.paths import strategy_proposal_path, strategy_proposals_dir
from stockbot.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from stockbot.shared.utils.time_utils import utc_now_iso


class StrategyProposalStoreError(ValueError):
    """요청 계약 위반(없는 제안·허용되지 않은 결정·사유 누락)."""


def load_proposal(
    observe_dir: str | Path | None, proposal_id: str,
) -> StrategyProposal | None:
    """제안 1건 판독. 부재/손상은 None(사유는 목록 판독기가 말한다)."""
    try:
        path = strategy_proposal_path(observe_dir, proposal_id)
    except ValueError:
        return None
    try:
        raw = read_json_or_none(path)
    except JSON_STATE_READ_ERRORS:
        return None
    if raw is None:
        return None
    try:
        return parse_strategy_proposal(raw)
    except StrategyProposalContractError:
        return None


def list_proposals(
    observe_dir: str | Path | None,
) -> tuple[list[StrategyProposal], list[str]]:
    """(제안 목록, 손상 사유들). 손상 1건이 나머지를 가리지 않는다."""
    root = strategy_proposals_dir(observe_dir)
    rows: list[StrategyProposal] = []
    broken: list[str] = []
    if not root.is_dir():
        return rows, broken
    for path in sorted(root.glob("*.json")):
        try:
            raw = read_json_or_none(path)
        except JSON_STATE_READ_ERRORS as exc:
            broken.append(f"{path.name}: 판독 불가({type(exc).__name__})")
            continue
        if raw is None:
            continue
        try:
            rows.append(parse_strategy_proposal(raw))
        except StrategyProposalContractError as exc:
            broken.append(f"{path.name}: {exc}"[:200])
    rows.sort(key=lambda item: item.extracted_at, reverse=True)
    return rows, broken


def proposals_snapshot(observe_dir: str | Path | None) -> dict[str, Any]:
    """화면 1회 렌더용 투영 — 미결정(신규·변형 먼저) / 이미 있음 / 결정 완료로 나눈다.

    ``EXISTS`` 를 접힌 자리로 내리는 것은 **숨김이 아니라 순서**다(카드에 건수와 목록이 그대로 있고
    사람이 펼치면 근거까지 보인다). 새 아이디어가 '이미 있음' 더미에 묻히지 않게 하는 것이 목적이다.
    """
    rows, broken = list_proposals(observe_dir)
    fresh = [item for item in rows if item.status == PROPOSAL_STATUS_PROPOSED]
    pending_new = [
        item for item in fresh
        if item.catalog is None or item.catalog.verdict != CATALOG_VERDICT_EXISTS
    ]
    pending_existing = [
        item for item in fresh
        if item.catalog is not None and item.catalog.verdict == CATALOG_VERDICT_EXISTS
    ]
    decided = [item for item in rows if item.status != PROPOSAL_STATUS_PROPOSED]
    if rows:
        status, reason = "OK", None
    elif broken:
        status, reason = "BROKEN", "전략 제안 기록을 읽지 못했습니다 — 아래 사유 참조."
    else:
        status, reason = (
            "EMPTY",
            "추출된 전략 제안이 없습니다 — 매매 기법·전략을 서술한 자료 PDF 를 "
            "data/inbox/reports/ 에 넣으면 로컬 LLM 이 읽고 후보를 올립니다.",
        )
    return {
        "status": status,
        "blank_reason": reason,
        "counts": {
            "total": len(rows), "pending_new": len(pending_new),
            "pending_existing": len(pending_existing), "decided": len(decided),
        },
        "pending_new": [item.to_dict() for item in pending_new],
        "pending_existing": [item.to_dict() for item in pending_existing],
        "decided": [item.to_dict() for item in decided],
        "broken": broken,
    }


def apply_decision(
    observe_dir: str | Path | None,
    proposal_id: str,
    *,
    decision: str,
    reason: str | None = None,
    actor: str = "desk",
    now_iso: str | None = None,
) -> StrategyProposal:
    """owner 결정(ADOPTED|REJECTED)을 제안 기록에 적용하고 저장한 값을 돌려준다.

    ADOPTED 는 **구현 착수가 아니다** — 다음 세션에 "채택된 전략 구현해"라고 지시할 대상 표시일 뿐,
    이 함수는 카탈로그·엔진·검색식 어디에도 쓰지 않는다.
    """
    normalized = str(decision or "").strip().upper()
    if normalized not in PROPOSAL_DECISIONS:
        raise StrategyProposalStoreError(
            f"decision must be one of {sorted(PROPOSAL_DECISIONS)}: {decision!r}"
        )
    note = (reason or "").strip() or None
    if normalized == PROPOSAL_STATUS_REJECTED and not note:
        raise StrategyProposalStoreError("기각에는 사유가 필요합니다(왜 버렸는지가 기록의 값)")
    current = load_proposal(observe_dir, proposal_id)
    if current is None:
        raise StrategyProposalStoreError(f"전략 제안을 찾지 못했습니다: {proposal_id}")
    updated = StrategyProposal(
        proposal_id=current.proposal_id,
        name=current.name,
        source_file=current.source_file,
        source_file_sha256=current.source_file_sha256,
        extracted_at=current.extracted_at,
        entry_logic=current.entry_logic,
        exit_logic=current.exit_logic,
        rationale=current.rationale,
        required_data=current.required_data,
        source_excerpt=current.source_excerpt,
        model=current.model,
        catalog=current.catalog,
        catalog_blank_reason=current.catalog_blank_reason,
        status=normalized,
        decided_at=now_iso or utc_now_iso(),
        decided_by=str(actor or "desk")[:64],
        decision_reason=note,
    )
    write_json(strategy_proposal_path(observe_dir, proposal_id), updated.to_dict())
    return updated


__all__ = [
    "StrategyProposalStoreError",
    "apply_decision",
    "list_proposals",
    "load_proposal",
    "proposals_snapshot",
]
