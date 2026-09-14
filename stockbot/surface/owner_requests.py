"""owner 요청 원장 — 봇이 **사람만 할 수 있는 일**을 남기는 단일 채널(네트워크 0 · 주문 0).

## 왜 있나

봇이 스스로 못 하는 일이 있다: KRX MDC 처럼 **로그인 세션**이 있어야 열리는 화면의 재수집,
발행처 **이용약관 확인**, 키 발급. 지금까지 이런 것은 provider 안의 ``UNSUPPORTED``·
``blank_reason`` 문자열로만 남아 owner 가 그 카드를 열어 봐야 알 수 있었다 — 즉 **owner 에게
말을 거는 경로가 없었다**(2026-09-06 실측: ``owner_request``·``owner_action`` grep 0건).

이 모듈이 그 경로다. 생산자(워커 슬롯)가 "지금 사람이 해야 하는 일"을 요청으로 발화하면
원장에 쌓이고, 데스크가 ①헤더 배지 ②지도 화면 요청사항 카드로 보여준다.

## 계약

* **요청 id 는 결정론**(``kind`` + 선택 ``key``)이라 같은 사정이 매 틱 재발화해도 항목은 하나다 —
  재발화는 ``last_seen_utc`` 갱신뿐이고 ``since_utc``(언제부터 기다리는가)는 보존된다.
* **해소는 각인이지 삭제가 아니다**. 생산자가 더 이상 발화하지 않으면 ``resolved_utc`` 를 찍고
  최근 :data:`MAX_RETAINED` 건까지 남긴다(open 은 상한과 무관하게 전건 보존).
* **조용한 해소 금지**. 생산자가 이번 회차에 *평가되지 않았으면*(예외로 건너뜀) 그 kind 의 열린
  요청은 손대지 않는다 — 판정을 못 한 것과 "이제 필요 없다"는 다른 사실이다.
* **절차 없는 요청 금지**. ``how_to`` 가 비면 값 자체를 거부한다(무엇을 하라는지 없는 알림은
  owner 에게 일이 아니라 소음이다).
* **알림은 주입**. 새로 열린 ACTION/URGENT 요청은 ``notify`` 콜러블이 주어졌을 때 **1회** 나가고
  ``notified_utc`` 로 각인된다(재발화 재전송 0). 전송 채널은 여기서 import 하지 않는다
  (``trade.infra.notify`` 와 같은 규약 — 코어는 채널 중립).

유일 writer = 분석 워커 슬롯(:func:`record_owner_requests`), 소비자 = 데스크
``/api/owner_requests``(:func:`load_owner_requests` → :func:`project_owner_requests`).
"""
from __future__ import annotations

from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from stockbot.shared.paths import owner_requests_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

OWNER_REQUESTS_SCHEMA = "owner_requests.v1"

#: 참고만 하면 되는 사실(놓쳐도 손해가 없다). 배지에 세지 않는다.
SEVERITY_INFO = "INFO"
#: owner 손이 필요하다(데이터 축 하나가 멈춰 있다). 배지에 센다.
SEVERITY_ACTION = "ACTION"
#: 지금 매매 판단이 잘못될 수 있다(핵심 축 정지·안전 관련). 배지에 센다.
SEVERITY_URGENT = "URGENT"

SEVERITIES = (SEVERITY_URGENT, SEVERITY_ACTION, SEVERITY_INFO)
#: 헤더 배지가 세는 등급 = "사람이 해야 할 일이 있다"는 것만. INFO 로 배지를 켜면 배지가 상시
#: 켜져 있어 아무도 보지 않게 된다.
ATTENTION_SEVERITIES = frozenset({SEVERITY_ACTION, SEVERITY_URGENT})
_SEVERITY_RANK = {name: index for index, name in enumerate(SEVERITIES)}

#: 원장 보존 상한(항목 수). open 은 이 상한에서 제외하고 resolved 만 최근순으로 자른다 —
#: 열린 요청이 보존 정책 때문에 사라지면 owner 는 자기가 할 일을 영영 못 본다.
MAX_RETAINED = 50


@dataclass(frozen=True)
class OwnerRequest:
    """생산자가 발화하는 요청 1건. ``request_id`` 는 값에서 결정론적으로 나온다."""

    kind: str
    title: str
    reason: str
    how_to: tuple[str, ...]
    severity: str
    source: str
    key: str = ""
    evidence: Mapping[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        if not self.kind.strip():
            raise ValueError("owner request kind must not be empty")
        if not self.title.strip() or not self.reason.strip():
            raise ValueError(f"owner request {self.kind} needs a title and a reason")
        if not self.how_to:
            raise ValueError(
                f"owner request {self.kind} needs how_to steps — "
                "절차 없는 요청은 owner 에게 일이 아니라 소음이다"
            )
        if self.severity not in _SEVERITY_RANK:
            raise ValueError(f"unknown owner request severity: {self.severity!r}")

    @property
    def request_id(self) -> str:
        return self.kind if not self.key else f"{self.kind}:{self.key}"


def _notify_message(row: Mapping[str, Any]) -> str:
    """알림 1줄(비밀 없음 · 채널 중립). 절차 첫 줄까지만 싣고 전문은 데스크가 보여준다."""
    steps = row.get("how_to") or ["—"]
    return (
        f"[owner 요청 · {row.get('severity')}] {row.get('title')} — {row.get('reason')} "
        f"(첫 단계: {steps[0]})"
    )


def _row(request: OwnerRequest, *, now: str) -> dict[str, Any]:
    return {
        "request_id": request.request_id,
        "kind": request.kind,
        "key": request.key,
        "title": request.title,
        "reason": request.reason,
        "how_to": list(request.how_to),
        "severity": request.severity,
        "source": request.source,
        "evidence": dict(request.evidence),
        "since_utc": now,
        "last_seen_utc": now,
        "resolved_utc": None,
        "notified_utc": None,
    }


def _load_rows(path: Path) -> list[dict[str, Any]]:
    """기존 항목. 부재는 빈 목록, 손상은 **경고 후** 빈 목록(원장은 알림 side-channel 이라
    손상 하나가 워커를 멈추게 두지 않는다 — 대신 사실을 로그로 남긴다)."""
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return []
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        log.warning("owner_requests_unreadable", extra={"path": str(path)})
        return []
    rows = raw.get("requests")
    if not isinstance(rows, list):
        return []
    return [row for row in rows if isinstance(row, dict) and row.get("request_id")]


def _sort_key(row: Mapping[str, Any]) -> tuple[int, str]:
    severity = str(row.get("severity") or SEVERITY_INFO)
    return (_SEVERITY_RANK.get(severity, len(SEVERITIES)), str(row.get("since_utc") or ""))


def _retain(rows: Sequence[dict[str, Any]]) -> list[dict[str, Any]]:
    """open 전건 + resolved 최근순으로 총 :data:`MAX_RETAINED` 건까지."""
    open_rows = [row for row in rows if row.get("resolved_utc") is None]
    resolved = sorted(
        (row for row in rows if row.get("resolved_utc") is not None),
        key=lambda row: str(row.get("resolved_utc") or ""),
        reverse=True,
    )
    room = max(0, MAX_RETAINED - len(open_rows))
    kept = sorted(open_rows, key=_sort_key) + resolved[:room]
    return kept


def record_owner_requests(
    active: Iterable[OwnerRequest],
    *,
    evaluated_kinds: Iterable[str],
    observe_dir: str | Path | None = None,
    now: str | None = None,
    notify: Callable[[str], Any] | None = None,
) -> dict[str, Any]:
    """이번 회차의 발화 목록으로 원장을 정산한다. 요약 dict 반환(절대 raise 하지 않을 의무는 없다 —
    호출자가 자기 try 로 감싼다).

    ``evaluated_kinds`` = 이번 회차에 **판정이 끝난** kind 집합. 여기 없는 kind 의 열린 요청은
    건드리지 않는다(생산자 예외 = 미판정 ≠ 해소). 여기 있는데 ``active`` 에 없으면 해소로 각인한다.
    """
    stamp = now or utc_now_iso()
    path = owner_requests_path(observe_dir)
    rows = _load_rows(path)
    by_id = {str(row["request_id"]): row for row in rows}
    kinds = set(evaluated_kinds)

    opened: list[str] = []
    reopened: list[str] = []
    active_ids: set[str] = set()
    for request in active:
        kinds.add(request.kind)
        request_id = request.request_id
        active_ids.add(request_id)
        existing = by_id.get(request_id)
        if existing is None:
            by_id[request_id] = _row(request, now=stamp)
            opened.append(request_id)
            continue
        if existing.get("resolved_utc") is not None:
            # 해소됐던 사정이 다시 발생 = 새 사건이다. id 는 같게 두되(이력이 한 줄로 읽힌다)
            # 대기 시작 시각과 통지 여부는 초기화한다.
            existing.update(_row(request, now=stamp))
            reopened.append(request_id)
            continue
        existing.update({
            # 가변 필드는 최신 사실로 덮는다(사유·절차·등급·증거는 상황에 따라 바뀐다).
            "title": request.title,
            "reason": request.reason,
            "how_to": list(request.how_to),
            "severity": request.severity,
            "source": request.source,
            "evidence": dict(request.evidence),
            "last_seen_utc": stamp,
        })

    resolved: list[str] = []
    for request_id, row in by_id.items():
        if request_id in active_ids or row.get("resolved_utc") is not None:
            continue
        if str(row.get("kind") or "") not in kinds:
            continue  # 이번 회차에 판정하지 못한 축 — 조용히 해소하지 않는다
        row["resolved_utc"] = stamp
        resolved.append(request_id)

    notified: list[str] = []
    if notify is not None:
        for row in by_id.values():
            if row.get("resolved_utc") is not None or row.get("notified_utc"):
                continue
            if str(row.get("severity") or "") not in ATTENTION_SEVERITIES:
                continue
            try:
                notify(_notify_message(row))
            except Exception as exc:  # side-channel — 전송 실패로 원장 정산을 깨지 않는다
                log.error("owner_request_notify_failed", extra={
                    "request_id": row.get("request_id"), "error": type(exc).__name__,
                })
                continue
            row["notified_utc"] = stamp
            notified.append(str(row.get("request_id")))

    kept = _retain(list(by_id.values()))
    write_json(path, {
        "schema": OWNER_REQUESTS_SCHEMA,
        "generated_at_utc": stamp,
        "requests": kept,
    })
    open_rows = [row for row in kept if row.get("resolved_utc") is None]
    return {
        "path": str(path),
        "opened": opened,
        "reopened": reopened,
        "resolved": resolved,
        "notified": notified,
        "open_count": len(open_rows),
        "attention_count": sum(
            1 for row in open_rows
            if str(row.get("severity") or "") in ATTENTION_SEVERITIES
        ),
    }


def load_owner_requests(observe_dir: str | Path | None = None) -> dict[str, Any] | JsonStateRead:
    """원장 판독. 부재·손상을 **구분해서** 돌려준다(둘 다 빈 목록으로 뭉개지 않는다)."""
    raw = read_json_state(owner_requests_path(observe_dir))
    if raw is JsonStateRead.MISSING:
        return JsonStateRead.MISSING
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return JsonStateRead.UNREADABLE
    return raw


def project_owner_requests(payload: dict[str, Any] | JsonStateRead) -> dict[str, Any]:
    """API·화면 투영. 열린 요청은 등급→대기 시작 순, 해소는 최근순 10건까지.

    부재(``MISSING``)와 손상(``UNREADABLE``)은 각각 다른 ``status`` 와 사유로 나간다 —
    "요청 0건"과 "원장을 못 읽음"은 화면에서 같은 그림이면 안 된다.
    """
    if payload is JsonStateRead.MISSING:
        return {
            "status": "MISSING", "generated_at_utc": None, "open_count": 0,
            "attention_count": 0, "requests": [], "resolved": [],
            "blank_reason": "owner 요청 원장이 아직 없습니다(분석 워커 요청 슬롯 미가동).",
        }
    if payload is JsonStateRead.UNREADABLE or not isinstance(payload, dict):
        return {
            "status": "UNREADABLE", "generated_at_utc": None, "open_count": 0,
            "attention_count": 0, "requests": [], "resolved": [],
            "blank_reason": "owner 요청 원장을 읽지 못했습니다(파일 손상).",
        }
    rows = [row for row in (payload.get("requests") or []) if isinstance(row, dict)]
    open_rows = sorted(
        (row for row in rows if row.get("resolved_utc") is None), key=_sort_key
    )
    resolved_rows = sorted(
        (row for row in rows if row.get("resolved_utc") is not None),
        key=lambda row: str(row.get("resolved_utc") or ""), reverse=True,
    )[:10]
    return {
        "status": "OK",
        "generated_at_utc": payload.get("generated_at_utc"),
        "open_count": len(open_rows),
        "attention_count": sum(
            1 for row in open_rows
            if str(row.get("severity") or "") in ATTENTION_SEVERITIES
        ),
        "requests": open_rows,
        "resolved": resolved_rows,
        "blank_reason": (
            None if open_rows
            else "지금 owner 가 해야 할 일이 없습니다(봇이 스스로 처리 중)."
        ),
    }


__all__ = [
    "ATTENTION_SEVERITIES",
    "MAX_RETAINED",
    "OWNER_REQUESTS_SCHEMA",
    "SEVERITIES",
    "SEVERITY_ACTION",
    "SEVERITY_INFO",
    "SEVERITY_URGENT",
    "OwnerRequest",
    "load_owner_requests",
    "project_owner_requests",
    "record_owner_requests",
]
