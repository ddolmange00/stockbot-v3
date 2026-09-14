"""표면→코어 요청 마커 프리미티브 (S6-B2 — 파일 경계).

keyless 운영표면(discord 봇)은 KIS 키가 없어 라이브 스캔이나 워치리스트 큐레이션을 **직접 실행할 수
없다**. 대신 요청을 JSON 마커 파일로 요청 디렉토리에 write 하고, 트레이드 러너(키 보유 프로세스)가
주기적으로 fail-soft 로 drain 해 집행한다. 이 모듈은 그 write/consume 양쪽의 단일 계약이다.

디렉토리 경계만 공유한다(코어 로직 import 0) — 표면은 :func:`write_request` 로 payload dict 만 남기고,
러너는 :func:`consume_requests` 로 순서대로(파일명=시각 정렬) 소비한다. best-effort-once 시맨틱:
소비 시 손상/핸들러 실패한 마커도 **삭제**해 poison-loop(무한 재시도)를 막는다 — 운영자 요청은 비필수
side-channel 이므로 유실이 매매를 막지 않는다(원칙: side-channel 은 tick 을 절대 차단하지 않는다).
"""
from __future__ import annotations

import uuid
from collections.abc import Callable
from pathlib import Path

from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now

log = get_logger(__name__)


def write_request(request_dir: str | Path, payload: dict) -> Path:
    """요청 payload 를 ``request_dir`` 아래 시각순-정렬 가능한 유니크 마커로 atomic-write. 쓴 경로 반환.

    파일명 = ``<UTC초정밀 timestamp>-<짧은 uuid>.json`` — 사전순 정렬이 곧 시각순이라 소비 순서가 결정적
    (같은 초 다중 요청도 uuid 로 충돌 회피). 디렉토리는 없으면 생성한다.
    """
    stamp = utc_now().strftime("%Y%m%dT%H%M%S%f")
    dest = Path(request_dir) / f"{stamp}-{uuid.uuid4().hex[:8]}.json"
    write_json(dest, payload)
    return dest


def consume_requests(request_dir: str | Path, handler: Callable[[dict], None]) -> int:
    """``request_dir`` 의 모든 요청 마커를 시각순으로 drain 해 ``handler`` 에 넘긴다. 적용 건수 반환.

    Fail-soft: 개별 마커의 손상/핸들러 예외를 잡아 로그만 남기고 그 마커를 삭제한다(poison-loop 방지).
    디렉토리 부재/빈 디렉토리 = 0(정상). 이 함수는 절대 raise 하지 않는다 — 러너 tick/scan 스레드로
    예외를 전파하지 않기 위함.
    """
    d = Path(request_dir)
    try:
        markers = sorted(p for p in d.glob("*.json") if p.is_file())
    except OSError as exc:
        log.warning("surface_request_dir_unreadable", extra={"dir": str(d), "error": repr(exc)})
        return 0
    applied = 0
    for marker in markers:
        # read_json_state = 전용 fail-safe 리더(절대 raise 안 함 — TypeError/RecursionError 급 손상
        # 포함 JSON_STATE_READ_ERRORS 전군을 UNREADABLE 로 흡수). 좁은 try/except 재구현 금지 —
        # (OSError, ValueError) 만 잡던 종전 코드는 깊은 중첩 마커의 RecursionError 로 스레드가 죽고
        # 마커가 unlink 전에 잔존해 재기동마다 재크래시하는 poison-loop 였다.
        raw = read_json_state(marker)
        if raw is JsonStateRead.MISSING:  # glob 후 소실(외부 정리 등) — 삭제할 것도 없음
            continue
        if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
            log.warning("surface_request_unreadable", extra={"file": marker.name})
            _unlink(marker)
            continue
        payload = raw
        try:
            handler(payload)
            applied += 1
        except Exception as exc:  # a surface request must never crash the consuming loop
            log.error("surface_request_apply_failed", extra={"file": marker.name, "error": repr(exc)})
        _unlink(marker)  # best-effort-once: drop the marker whether applied or failed
    return applied


def _unlink(path: Path) -> None:
    try:
        path.unlink()
    except OSError as exc:
        log.warning("surface_request_unlink_failed", extra={"file": path.name, "error": repr(exc)})
