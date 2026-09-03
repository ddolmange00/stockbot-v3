"""Typed operator commands that leave a keyless surface as files only.

Producer of two durable request kinds that any operator surface (web Desk = ``dashboard.app``)
may submit without a broker client, KIS key, or order capability:

* :func:`submit_watchlist_command` — PENDING receipt first, then a disposable wake-up marker that
  ``trade.infra.surface_intake.consume_watchlist_requests`` applies (receipt lifecycle
  PENDING → APPLIED/REJECTED/DROPPED). Membership itself is never mutated here.
* :func:`submit_external_position_annotation` — one local ``MANUAL_EXTERNAL`` position annotation
  (thesis/strategy/stop/target/horizon). Never contacts a broker and never grants execution
  authority; ``trade.infra.surface_export`` joins it back as ``ADVISORY_ONLY`` PositionReview.

Both functions moved here (2026-08-01) when the curses Desk (``surface/desk/``) was retired for the
single web Desk: they were never TUI logic, only the keyless request producers behind it.
"""
from __future__ import annotations

import hashlib
import uuid
from datetime import UTC, datetime
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any

from trade.infra.external_position_annotations import (
    ExternalPositionAnnotation,
    ExternalPositionAnnotationStore,
)
from trade.infra.surface_command_receipts import (
    CommandAction,
    CommandReceiptStatus,
    SurfaceCommandReceipt,
    SurfaceCommandReceiptStore,
)
from trade.infra.surface_requests import write_request
from trade.shared.contracts.watchlist import (
    LLM_WATCHLIST_ACTOR,
    LLM_WATCHLIST_REQUEST_PREFIX,
    WATCHLIST_ACTION_SETUP_WAIT,
    WatchlistRegistrationProvenance,
)
from trade.shared.paths import external_position_annotations_path, watchlist_requests_dir
from trade.shared.utils.time_utils import utc_now_iso

# 주석 입력 총량 상한(문자). 한 요청이 원장을 무한히 키우지 못하게 하는 방어선이며, 구 TUI 의
# 한 줄 입력 상한과 같은 예산을 구조화 필드 합계에 적용한다.
ANNOTATION_INPUT_MAX_CHARS = 1000


def submit_llm_watchlist_proposals(
    state_dir: str | Path,
    *,
    manifest: dict[str, Any],
    created_at: str,
) -> tuple[SurfaceCommandReceipt, ...]:
    """Turn exact manifest WATCH rows into idempotent proposal receipts, never membership writes."""
    if not isinstance(manifest, dict) or manifest.get("active") is not True:
        return ()
    manifest_id = str(manifest.get("manifest_id") or "").strip()
    if not manifest_id:
        raise ValueError("active Shadow manifest requires manifest_id")
    rows = manifest.get("scenarios")
    if not isinstance(rows, list):
        raise ValueError("active Shadow manifest scenarios must be a list")
    model = str(manifest.get("source_model") or "unknown")[:100]
    # DK-18 S5-③④: 이 manifest 의 선택은 LLM 이 냈을 수도, 결정론 fallback 이 냈을 수도 있다.
    # 결정론 선택을 "LLM 제안"이라고 적으면 운영자 receipt 가 거짓말이 된다.
    selection_source = str(manifest.get("selection_source") or "LLM_SELECTED").strip()
    label = "LLM" if selection_source == "LLM_SELECTED" else selection_source
    receipts: list[SurfaceCommandReceipt] = []
    seen_symbols: set[str] = set()
    for row in sorted(
        (item for item in rows if isinstance(item, dict)),
        key=lambda item: int(item.get("priority") or 1_000_000),
    ):
        symbol = str(row.get("symbol") or "").strip()
        if not symbol or symbol in seen_symbols:
            continue
        seen_symbols.add(symbol)
        provenance = WatchlistRegistrationProvenance(
            source_context="AUTO",
            symbol=symbol,
            market="KR",
            candidate_id=row.get("candidate_id"),
            scan_run_id=row.get("scan_run_id"),
            bar_revision=row.get("bar_revision"),
            scenario_id=row.get("scenario_id"),
            scenario_revision=row.get("scenario_revision"),
        )
        digest = hashlib.sha256(f"{manifest_id}|{symbol}".encode()).hexdigest()[:24]
        conviction = row.get("conviction")
        reason = (
            f"{label} WATCH proposal | manifest={manifest_id} | model={model} | "
            f"conviction={conviction}"
        )[:500]
        receipts.append(submit_watchlist_command(
            state_dir,
            action=CommandAction.ADD_WATCHLIST,
            symbol=symbol,
            actor=LLM_WATCHLIST_ACTOR,
            reason=reason,
            action_state=WATCHLIST_ACTION_SETUP_WAIT,
            registration_provenance=provenance,
            request_id=f"{LLM_WATCHLIST_REQUEST_PREFIX}{digest}",
            created_at=created_at,
        ))
    return tuple(receipts)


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
) -> SurfaceCommandReceipt:
    """Persist PENDING first, then emit a disposable wake-up marker."""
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
        return store.create_pending(receipt)
    store.create_pending(receipt)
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
    "submit_external_position_annotation",
    "submit_llm_watchlist_proposals",
    "submit_watchlist_command",
]
