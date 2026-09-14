"""표면 요청 마커 → 코어 집행 (legacy marker + durable typed receipt).

keyless discord 표면이 남긴 요청 마커(:mod:`trade.infra.surface_requests`)를 트레이드 러너가 fail-soft
로 소비해 집행한다. 현재 = 수동 워치리스트 등록/제거(:class:`WatchlistCurationStore`, source="manual").

레이어: :mod:`trade.strategy.watchlist`(순수 스토어)는 상위(infra)를 import 하지 않으므로, 스토어 +
요청 마커를 엮는 조립은 여기(infra)에 둔다. 러너 스레드에서 주기 호출되며 절대 raise 하지 않는다.
"""
from __future__ import annotations

import hashlib
from datetime import datetime
from pathlib import Path

from stockbot.analysis.nominate_candidate import (
    EvaluationRequestError,
    EvaluationRequestState,
    ScenarioEvaluationStore,
)
from stockbot.scenario.scenario_queue import (
    ScenarioQueueStore,
    ScenarioState,
    ScenarioStoreError,
    ScenarioStoreUnavailableError,
)
from stockbot.scenario.watchlist import (
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    WatchlistRecord,
    WatchlistStoreError,
    add_registration,
    remove_registration,
    set_action_state,
    set_classification,
    update_note,
)
from stockbot.shared.contracts.watchlist import (
    LLM_WATCHLIST_ACTOR,
    LLM_WATCHLIST_REQUEST_PREFIX,
)
from stockbot.shared.paths import (
    DATA_STATE_DIR,
    scenario_queue_path,
    watchlist_path,
    watchlist_requests_dir,
)
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    TransientAccessError,
    read_json_state,
    retry_transient_access,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso
from stockbot.surface.operator_commands import (
    BASELINE_WATCHLIST_ACTOR,
    BASELINE_WATCHLIST_REQUEST_PREFIX,
    PROPOSAL_ONLY_DETAIL,
)
from stockbot.surface.surface_command_receipts import (
    CommandAction,
    CommandReceiptError,
    CommandReceiptStatus,
    SurfaceCommandReceipt,
    SurfaceCommandReceiptStore,
)

log = get_logger(__name__)

_MANUAL_SOURCE = "manual"
_VALID_ACTIONS = ("add", "remove")


def _is_proposal_only(payload: dict) -> bool:
    """결정론 baseline 제안은 멤버십을 만들지 않는다(DK-18 S5-⑥).

    생산자(:func:`trade.application.operator_commands.submit_llm_watchlist_proposals`)는 fallback
    선택에 마커를 아예 쓰지 않으므로 정상 경로에서는 이 마커가 존재하지 않는다. 그래도 여기서
    한 번 더 막는 이유 = 이 어휘의 요청이 어떤 경로로든(수동 재큐잉·구 마커 잔존·미래 생산자)
    intake 에 도달하면 "LLM 이 고른 것만 자동 등록" 정책이 조용히 깨지기 때문이다.
    """
    if not payload.get("request_id"):
        return False
    actor = str(payload.get("actor") or "")
    request_id = str(payload.get("request_id") or "")
    return (
        actor == BASELINE_WATCHLIST_ACTOR
        or request_id.startswith(BASELINE_WATCHLIST_REQUEST_PREFIX)
    )


def _registration_source(payload: dict) -> str:
    if not payload.get("request_id"):
        return _MANUAL_SOURCE
    receipt = SurfaceCommandReceipt.from_dict(payload)
    provenance = receipt.registration_provenance
    # "auto" = LLM 이 실제로 고른 선택만. 결정론 fallback 은 이 삼중을 쓰지 않으므로 여기 걸리지
    # 않고, 애초에 _is_proposal_only 가 등록 자체를 거절한다.
    if (
        receipt.action is CommandAction.ADD_WATCHLIST
        and receipt.actor == LLM_WATCHLIST_ACTOR
        and receipt.request_id.startswith(LLM_WATCHLIST_REQUEST_PREFIX)
        and provenance is not None
        and provenance.source_context == "AUTO"
        and provenance.candidate_id is not None
        and provenance.scenario_id is not None
    ):
        return "auto"
    return _MANUAL_SOURCE


def _queue_revision(path: Path) -> str:
    """큐 파일 내용 해시(evidence revision). 부재/판독 실패는 사유를 구분해 라벨한다.

    S10-c: 일시적 경합(Windows 공유 위반)은 바운디드 재시도로 흡수하고, 소진해도 "MISSING"(부재)으로
    강등하지 않는다 — 파일이 멀쩡히 있는데 근거 라벨만 사라지면 전이 근거가 조용히 거짓이 된다.
    """
    try:
        digest = hashlib.sha256(
            retry_transient_access(path.read_bytes, what="read", path=path)
        ).hexdigest()[:16]
    except TransientAccessError as exc:
        log.warning(
            "scenario_queue_revision_transient_denied",
            extra={"path": str(path), "reason": "TRANSIENT_ACCESS_DENIED",
                   "error": str(exc)[:200]},
        )
        return "scenario_queue:TRANSIENT_ACCESS_DENIED"
    except FileNotFoundError:
        return "scenario_queue:MISSING"
    except OSError as exc:
        log.warning(
            "scenario_queue_revision_unreadable",
            extra={"path": str(path), "error": str(exc)[:200]},
        )
        return "scenario_queue:UNREADABLE"
    return f"scenario_queue:{digest}"


def consume_scenario_evaluation_requests(
    state_dir: str | Path | None = None, *, now: datetime
) -> int:
    """Advance only evaluation states proven by pinned expiry or the exact scenario queue record.

    Missing queue records are deliberately not interpreted as INVALIDATED/ENTERED: terminal queue
    records are evicted, so that distinction requires the durable transition/position lineage added
    by the following position slice.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    evaluations = ScenarioEvaluationStore(root)
    catalog = evaluations.load_all()
    try:
        queue_records = ScenarioQueueStore(scenario_queue_path(root)).active_records()
    except ScenarioStoreUnavailableError as exc:
        # S10-c: 파일 경합(재시도 소진) — 손상이 아니다. 같은 fail-soft(이번 패스 스킵)지만 사유를
        # 분리해 로그한다. 다음 패스가 그대로 재시도한다(상태 전이 없음 = 유실 없음).
        log.warning(
            "scenario_evaluation_queue_contended",
            extra={"reason": "TRANSIENT_ACCESS_DENIED", "error": str(exc)[:300]},
        )
        return 0
    except ScenarioStoreError as exc:
        log.warning("scenario_evaluation_queue_unreadable", extra={"error": str(exc)[:300]})
        return 0
    by_id = {record.scenario_id: record for record in queue_records}
    revision = _queue_revision(scenario_queue_path(root))
    changed = 0
    for request in catalog.requests:
        if request.state in {
            EvaluationRequestState.ENTERED, EvaluationRequestState.REJECTED,
            EvaluationRequestState.EXPIRED, EvaluationRequestState.INVALIDATED,
        }:
            continue
        valid_until = datetime.fromisoformat(request.valid_until.replace("Z", "+00:00"))
        try:
            if now >= valid_until:
                evaluations.transition(
                    request.request_id, EvaluationRequestState.EXPIRED, at=now.isoformat(),
                    reason="pinned scenario valid_until elapsed",
                    evidence_revision=request.scenario_revision,
                )
                changed += 1
                continue
            record = by_id.get(request.scenario_id)
            if record is None:
                continue
            if (
                record.scenario_revision != request.scenario_revision
                or record.match_set_id != request.match_set_id
            ):
                evaluations.transition(
                    request.request_id, EvaluationRequestState.REJECTED, at=now.isoformat(),
                    reason="queue scenario identity differs from nominated revision",
                    evidence_revision=revision,
                )
                changed += 1
                continue
            if request.state is EvaluationRequestState.REQUESTED:
                evaluations.transition(
                    request.request_id, EvaluationRequestState.WATCHING, at=now.isoformat(),
                    reason="exact scenario revision attached to evaluation queue",
                    evidence_revision=revision,
                )
                changed += 1
                request = evaluations.load(request.request_id) or request
            if request.state is EvaluationRequestState.WATCHING and record.state in {
                ScenarioState.TRIGGERED, ScenarioState.SUBMITTED_LEG1, ScenarioState.SUBMITTED_LEG2,
            }:
                evaluations.transition(
                    request.request_id, EvaluationRequestState.READY, at=now.isoformat(),
                    reason=f"scenario queue reached {record.state.value}",
                    evidence_revision=revision,
                )
                changed += 1
        except EvaluationRequestError as exc:
            log.warning(
                "scenario_evaluation_transition_failed",
                extra={"request_id": request.request_id, "error": str(exc)[:300]},
            )
    return changed


def _command_action(payload: dict) -> CommandAction:
    raw = str(payload.get("action") or "").strip()
    normalized = {
        "add": CommandAction.ADD_WATCHLIST,
        "remove": CommandAction.REMOVE_WATCHLIST,
        **{item.value: item for item in CommandAction},
    }.get(raw.lower() if raw.lower() in _VALID_ACTIONS else raw.upper())
    if normalized is None:
        raise ValueError(f"unknown action {raw!r}")
    return normalized


def _requested_classification(payload: dict) -> str | None:
    """ADD 요청이 함께 실은 분류 코드(없으면 None). 빈 문자열은 "분류 없음"과 같다."""
    raw = payload.get("classification")
    if not isinstance(raw, str):
        return None
    return raw.strip() or None


def _requested_action_state(payload: dict) -> str | None:
    """ADD 요청이 함께 실은 행동 코드(없으면 None). 빈 문자열은 "행동 없음"과 같다."""
    raw = payload.get("action_state")
    if not isinstance(raw, str):
        return None
    return raw.strip() or None


def _apply_one(
    records: dict[str, WatchlistRecord], payload: dict, *, on_date: str
) -> dict[str, WatchlistRecord]:
    """단일 워치 요청 payload 를 records 맵에 적용(새 맵 반환). 형식 오류 = ValueError(소비자가 로그·drop)."""
    normalized_action = _command_action(payload)
    symbol = str(payload.get("symbol") or "").strip()
    reason = str(payload.get("reason") or "").strip()
    if not symbol:
        raise ValueError("symbol required")
    if normalized_action is CommandAction.ADD_WATCHLIST:
        updated = add_registration(
            records,
            symbol,
            _registration_source(payload),
            reason or "manual surface request",
            on_date=on_date,
            registration_provenance=(
                SurfaceCommandReceipt.from_dict(payload).registration_provenance
                if payload.get("request_id") else None
            ),
        )
        # SC-5: 등록과 분류 스탬프를 **한 마커 한 save** 로 묶는다. 마커 2개(add → classify)로
        # 나누면 같은 마이크로초에 쓰인 두 마커의 정렬이 uuid 로 뒤집힐 때 classify 가 먼저 적용돼
        # "활성 멤버 아님"으로 조용히 버려진다. 기존 분류는 덮지 않는다(None 일 때만 채움) —
        # add_registration 의 capture_price/scan_strategy backfill 규율과 같다: 운영자가 손으로 바꾼
        # 분류를 재등록(하트 재클릭)이 되돌리면 안 된다.
        requested = _requested_classification(payload)
        if requested is not None and updated[symbol].classification is None:
            updated = set_classification(updated, symbol, requested)
        requested_action = _requested_action_state(payload)
        if requested_action is not None and updated[symbol].action_state is None:
            updated = set_action_state(updated, symbol, requested_action)
        return updated
    if normalized_action is CommandAction.REMOVE_WATCHLIST:
        return remove_registration(
            records, symbol, reason or "manual surface removal", on_date=on_date
        )
    if normalized_action is CommandAction.UPDATE_WATCHLIST_NOTE:
        return update_note(records, symbol, payload.get("note"))
    if normalized_action is CommandAction.SET_WATCHLIST_CLASSIFICATION:
        return set_classification(records, symbol, payload.get("classification"))
    return set_action_state(records, symbol, payload.get("action_state"))


def _typed_effect_satisfied(records: dict[str, WatchlistRecord], payload: dict) -> bool:
    """Crash-retry reconciliation: detect the exact requested state without touching lifecycle."""
    action = _command_action(payload)
    symbol = str(payload.get("symbol") or "").strip()
    record = records.get(symbol)
    if action is CommandAction.ADD_WATCHLIST:
        if record is None or not record.active:
            return False
        desired = (
            SurfaceCommandReceipt.from_dict(payload).registration_provenance
            if payload.get("request_id") else None
        )
        if desired is not None and record.registration_provenance is None:
            return False
        # 분류 스탬프는 backfill 이라 "이미 분류가 있으면 요청은 충족된 것"이다(덮어쓰기 없음).
        classification_satisfied = (
            _requested_classification(payload) is None or record.classification is not None
        )
        action_satisfied = (
            _requested_action_state(payload) is None or record.action_state is not None
        )
        return classification_satisfied and action_satisfied
    if action is CommandAction.REMOVE_WATCHLIST:
        return record is None or not record.active
    if record is None or not record.active:
        return False
    if action is CommandAction.UPDATE_WATCHLIST_NOTE:
        requested = payload.get("note")
        normalized = requested.strip() if isinstance(requested, str) else None
        return record.user_note == (normalized or None)
    if action is CommandAction.SET_WATCHLIST_CLASSIFICATION:
        requested = payload.get("classification")
        normalized = requested.strip() if isinstance(requested, str) else None
        return record.classification == (normalized or None)
    requested = payload.get("action_state")
    normalized = requested.strip() if isinstance(requested, str) else None
    return record.action_state == (normalized or None)


def _unlink(path: Path) -> None:
    try:
        path.unlink()
    except OSError as exc:
        log.warning("watchlist_request_unlink_failed", extra={"file": path.name, "error": repr(exc)})


def consume_watchlist_requests(
    state_dir: str | Path | None = None, *, on_date: str | None = None, market: str = "KR"
) -> int:
    """Apply markers in order and delete only after effect + terminal receipt are durable.

    Fail-soft: 스토어가 손상돼 load 가 실패하면 요청을 drain 하지 않고 0 을 반환한다(스토어 복구 후 재시도).
    개별 마커의 형식 오류/적용 실패는 :func:`consume_requests` 가 잡아 로그·drop 한다. never raise.
    save 가 실패하면(드물게 — 디스크 풀 등) 이미 drain 된 유효 요청을 요청 dir 에 재큐잉해 다음 tick 이
    재시도한다(operator 가 ack 받은 요청의 조용한 유실 방지 — add/remove 적용은 멱등이라 재적용 안전).

    전체 load→변형→save 사이클은 :data:`~trade.strategy.watchlist.CURATION_WRITE_LOCK` 안에서 수행 —
    같은 프로세스의 스캔 스레드(스캔 후 자동 큐레이션)와의 lost-update 방지.
    """
    normalized_market = str(market).strip().upper()
    if normalized_market not in {"KR", "US"}:
        log.error("watchlist_intake_market_invalid", extra={"market": market})
        return 0
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    store = WatchlistCurationStore(watchlist_path(root))
    receipt_store = SurfaceCommandReceiptStore(root)
    requests_dir = watchlist_requests_dir(root)
    with CURATION_WRITE_LOCK:
        try:
            records = store.load()
        except WatchlistStoreError as exc:
            log.warning("watchlist_intake_store_unloadable", extra={"error": repr(exc)})
            return 0
        trading_date = on_date or market_trading_date(normalized_market)
        try:
            markers = sorted(path for path in requests_dir.glob("*.json") if path.is_file())
        except OSError as exc:
            log.warning("watchlist_request_dir_unreadable", extra={"error": repr(exc)})
            return 0
        applied = 0
        for marker in markers:
            raw = read_json_state(marker)
            if raw is JsonStateRead.MISSING:
                continue
            if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
                log.warning("watchlist_request_unreadable", extra={"file": marker.name})
                _unlink(marker)
                continue
            payload = raw
            request_id = payload.get("request_id")
            typed = isinstance(request_id, str) and bool(request_id.strip())
            receipt = None
            if typed:
                try:
                    marker_receipt = SurfaceCommandReceipt.from_dict(payload)
                    receipt = receipt_store.load(request_id)
                    if receipt is None:
                        raise CommandReceiptError("PENDING receipt missing")
                    if receipt.status is not CommandReceiptStatus.PENDING:
                        _unlink(marker)  # terminal duplicate: effect must not run again
                        continue
                    if marker_receipt != receipt:
                        raise CommandReceiptError("marker payload differs from PENDING receipt")
                except CommandReceiptError as exc:
                    log.error(
                        "watchlist_typed_request_invalid",
                        extra={"file": marker.name, "request_id": request_id, "error": str(exc)},
                    )
                    if receipt is not None and receipt.status is CommandReceiptStatus.PENDING:
                        try:
                            receipt_store.transition(
                                request_id,
                                CommandReceiptStatus.REJECTED,
                                completed_at=utc_now_iso(),
                                detail=str(exc)[:300],
                            )
                        except (CommandReceiptError, OSError):
                            break  # leave marker for retry; never claim a terminal result
                    _unlink(marker)
                    continue
            if _is_proposal_only(payload):
                # 제안 전용 어휘 = 멤버십 금지. 마커는 소비하되 원장은 건드리지 않고 사유를 남긴다.
                if receipt is not None:
                    try:
                        receipt_store.transition(
                            request_id,
                            CommandReceiptStatus.REJECTED,
                            completed_at=utc_now_iso(),
                            detail=PROPOSAL_ONLY_DETAIL,
                        )
                    except (CommandReceiptError, OSError):
                        break  # receipt 불확실: 마커를 남겨 다음 tick 에 재시도
                log.info(
                    "watchlist_proposal_only_not_registered",
                    extra={"file": marker.name, "request_id": request_id},
                )
                _unlink(marker)
                continue
            try:
                updated = (
                    records
                    if typed and _typed_effect_satisfied(records, payload)
                    else _apply_one(records, payload, on_date=trading_date)
                )
            except (ValueError, WatchlistStoreError) as exc:
                if typed:
                    try:
                        receipt_store.transition(
                            request_id,
                            CommandReceiptStatus.REJECTED,
                            completed_at=utc_now_iso(),
                            detail=str(exc)[:300],
                        )
                    except (CommandReceiptError, OSError):
                        break  # receipt uncertain: retain marker for deterministic retry
                log.error(
                    "watchlist_request_rejected",
                    extra={"file": marker.name, "error": repr(exc)},
                )
                _unlink(marker)
                continue
            changed = updated != records
            if changed:
                try:
                    store.save(updated)
                except OSError as exc:
                    log.error("watchlist_intake_save_failed", extra={"error": repr(exc)})
                    break  # original marker remains; preserve ordering and retry next tick
                records = updated
            if typed:
                try:
                    receipt_store.transition(
                        request_id,
                        CommandReceiptStatus.APPLIED,
                        completed_at=utc_now_iso(),
                        detail="membership state persisted" if changed else "idempotent",
                    )
                except (CommandReceiptError, OSError) as exc:
                    log.error(
                        "watchlist_receipt_persist_failed",
                        extra={"request_id": request_id, "error": repr(exc)},
                    )
                    break  # effect may exist; marker remains and idempotent retry closes receipt
            _unlink(marker)
            applied += 1
        if applied:
            log.info("watchlist_intake_applied", extra={"applied": applied})
        return applied
