"""Typed operator commands that leave a keyless surface as files only.

Producer of two durable request kinds that any operator surface (web Desk = ``dashboard.app``)
may submit without a broker client, KIS key, or order capability:

* :func:`submit_watchlist_command` — PENDING receipt first, then a disposable wake-up marker that
  ``trade.infra.surface_intake.consume_watchlist_requests`` applies (receipt lifecycle
  PENDING → APPLIED/REJECTED/DROPPED). Membership itself is never mutated here. With
  ``apply_membership=False`` no marker is written at all: the request stays a durable proposal
  (closed REJECTED with :data:`PROPOSAL_ONLY_DETAIL`) that no consumer can turn into membership.
* :func:`submit_external_position_annotation` — one local ``MANUAL_EXTERNAL`` position annotation
  (thesis/strategy/stop/target/horizon). Never contacts a broker and never grants execution
  authority; ``trade.infra.surface_export`` joins it back as ``ADVISORY_ONLY`` PositionReview.

Both functions moved here (2026-08-01) when the curses Desk (``surface/desk/``) was retired for the
single web Desk: they were never TUI logic, only the keyless request producers behind it.
"""
from __future__ import annotations

import uuid
from datetime import UTC, datetime
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any

from stockbot.portfolio.external_position_annotations import (
    ExternalPositionAnnotation,
    ExternalPositionAnnotationStore,
)
from stockbot.shared.contracts.watchlist import (
    WatchlistRegistrationProvenance,
)
from stockbot.shared.paths import external_position_annotations_path, watchlist_requests_dir
from stockbot.shared.utils.time_utils import utc_now_iso
from stockbot.surface.surface_command_receipts import (
    CommandAction,
    CommandReceiptStatus,
    SurfaceCommandReceipt,
    SurfaceCommandReceiptStore,
)
from stockbot.surface.surface_requests import write_request

# 주석 입력 총량 상한(문자). 한 요청이 원장을 무한히 키우지 못하게 하는 방어선이며, 구 TUI 의
# 한 줄 입력 상한과 같은 예산을 구조화 필드 합계에 적용한다.
ANNOTATION_INPUT_MAX_CHARS = 1000

# 결정론 baseline 선택의 제안 어휘(DK-18 S5-⑥). LLM 어휘(``LLM_WATCHLIST_*``)와 분리해 두 출처가
# receipt·intake 에서 절대 섞이지 않게 한다 — 이 actor/prefix 는 **제안 전용**이라 멤버십을 만들지
# 않으며, 소비자(:mod:`stockbot.surface.surface_intake`)도 같은 어휘로 등록을 거절한다.
BASELINE_WATCHLIST_ACTOR = "deterministic_shadow_baseline"
BASELINE_WATCHLIST_REQUEST_PREFIX = "baseline-watch-"
# 제안 전용 receipt 의 종결 사유. PENDING 으로 남기면 표면이 "집행 대기 명령"으로 오해한다.
PROPOSAL_ONLY_DETAIL = (
    "proposal only: deterministic fallback selection never writes watchlist membership"
)


def submit_watchlist_command(
    state_dir: str | Path,
    *,
    action: CommandAction,
    symbol: str,
    actor: str,
    reason: str | None = None,
    note: str | None = None,
    classification: str | None = None,
    action_state: str | None = None,
    registration_provenance: WatchlistRegistrationProvenance | None = None,
    request_id: str | None = None,
    created_at: str | None = None,
    apply_membership: bool = True,
) -> SurfaceCommandReceipt:
    """Persist PENDING first, then emit a disposable wake-up marker.

    ``apply_membership=False`` records the request as a durable **proposal only**: no wake-up
    marker is written, so the intake never mutates membership, and the receipt is closed
    immediately as REJECTED with :data:`PROPOSAL_ONLY_DETAIL` (a receipt left PENDING would be
    projected as an overdue/UNKNOWN operator command that nobody is going to apply).
    """
    root = Path(state_dir)
    receipt = SurfaceCommandReceipt(
        request_id=request_id or f"desk-{uuid.uuid4().hex}",
        action=action,
        actor=actor,
        symbol=symbol,
        created_at=created_at or utc_now_iso(),
        reason=reason,
        note=note,
        classification=classification,
        action_state=action_state,
        registration_provenance=registration_provenance,
    )
    store = SurfaceCommandReceiptStore(root)
    existing = store.load(receipt.request_id)
    if existing is not None:
        # 같은 request_id 재제출: payload 동일성만 검증하고 현재(종결 포함) receipt 를 돌려준다.
        return store.create_pending(receipt)
    store.create_pending(receipt)
    if not apply_membership:
        return store.transition(
            receipt.request_id,
            CommandReceiptStatus.REJECTED,
            completed_at=utc_now_iso(),
            detail=PROPOSAL_ONLY_DETAIL,
        )
    try:
        write_request(watchlist_requests_dir(root), receipt.to_dict())
    except OSError as exc:
        return store.transition(
            receipt.request_id,
            CommandReceiptStatus.DROPPED,
            completed_at=utc_now_iso(),
            detail=f"marker write failed: {exc}",
        )
    return receipt


def _optional_text(value: object, name: str) -> str | None:
    """Empty / '-' / null-ish text means "not provided"; anything else must be a string."""
    if value is None:
        return None
    if not isinstance(value, str):
        raise ValueError(f"{name} must be text")
    normalized = value.strip()
    return None if normalized in {"", "-", "NONE", "none", "null", "NULL"} else normalized


def _optional_decimal(value: object, name: str) -> Decimal | None:
    """JSON number or decimal text → positive finite Decimal (lossless via str), or None."""
    if value is None:
        return None
    if isinstance(value, bool):
        raise ValueError(f"{name} must be a decimal or '-'")
    if isinstance(value, (int, float)):
        raw: str | None = str(value)
    else:
        raw = _optional_text(value, name)
    if raw is None:
        return None
    try:
        parsed = Decimal(raw)
    except InvalidOperation as exc:
        raise ValueError(f"{name} must be a decimal or '-'") from exc
    if not parsed.is_finite() or parsed <= 0:
        raise ValueError(f"{name} must be finite and positive")
    return parsed


def submit_external_position_annotation(
    state_dir: str | Path,
    *,
    row: dict[str, Any],
    thesis: object = None,
    strategy_tag: object = None,
    stop: object = None,
    target: object = None,
    horizon: object = None,
    delete: bool = False,
    actor: str,
    request_id: str | None = None,
    updated_at: str | None = None,
) -> dict[str, Any]:
    """Persist one local manual-position annotation; never contact a broker.

    ``row`` is the observed ``MANUAL_EXTERNAL`` lane row (``surface_snapshot.v1``
    ``positions.lanes.MANUAL_EXTERNAL.items``) — identity comes from the broker-observed position,
    not from caller-supplied text, so a bot-owned or invented position can never be annotated.
    """
    lane = row.get("_position_lane") or row.get("ownership")
    if lane != "MANUAL_EXTERNAL" or row.get("ownership") != "MANUAL_EXTERNAL":
        raise ValueError("external annotation is allowed only for MANUAL_EXTERNAL positions")
    position_id = row.get("position_id") or row.get("trade_id")
    symbol = row.get("symbol")
    if not isinstance(position_id, str) or not position_id.strip():
        raise ValueError("manual external position_id is required")
    if not isinstance(symbol, str) or not symbol.strip():
        raise ValueError("manual external symbol is required")
    budget = sum(
        len(value) for value in (thesis, strategy_tag, stop, target, horizon)
        if isinstance(value, str)
    )
    if budget > ANNOTATION_INPUT_MAX_CHARS:
        raise ValueError(
            f"annotation input must contain at most {ANNOTATION_INPUT_MAX_CHARS} characters"
        )
    timestamp = updated_at or datetime.now(UTC).isoformat()
    identity = request_id or f"desk-annotation-{uuid.uuid4().hex}"
    store = ExternalPositionAnnotationStore(external_position_annotations_path(state_dir))
    if delete:
        return store.remove(
            position_id,
            symbol=symbol,
            updated_at=timestamp,
            request_id=identity,
            actor=actor,
        )
    thesis_text = _optional_text(thesis, "thesis")
    if thesis_text is None:
        raise ValueError("thesis is required; send delete=true to remove the annotation")
    annotation = ExternalPositionAnnotation(
        position_id=position_id,
        symbol=symbol,
        thesis=thesis_text,
        strategy_tag=_optional_text(strategy_tag, "strategy_tag"),
        stop=_optional_decimal(stop, "stop"),
        target=_optional_decimal(target, "target"),
        horizon=_optional_text(horizon, "horizon"),
        updated_at=timestamp,
    )
    return store.put(annotation, request_id=identity, actor=actor)


__all__ = [
    "ANNOTATION_INPUT_MAX_CHARS",
    "BASELINE_WATCHLIST_ACTOR",
    "BASELINE_WATCHLIST_REQUEST_PREFIX",
    "PROPOSAL_ONLY_DETAIL",
    "submit_external_position_annotation",
    "submit_watchlist_command",
]
