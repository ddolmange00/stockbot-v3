"""KRX Open API 키 하나의 하루 호출 원장 — 모든 KRX Open API 호출(`krx_daily.fetch_block`)이 호출 **전에** 한 번씩 예약한다.

KRX Open API 이용약관 제8조④: 키 하나당 하루(매일 0시~24시, 한국거래소의 하루 = KST) 10,000회. 같은 키를 쓰는 일봉 적재 ·
시장 맥락 · 종목 마스터 · 상장일 · 백필 · 옵션 체인이 각자 세면 합이 넘을 수 있다(G2-T4 2) — 그래서 원장은 job 이 아니라 키에
붙는다: ``<state>/krx_openapi/calls.<키 지문>.json`` (지문 = 키 sha256 앞 12자 — 키 자체는 어디에도 쓰지 않는다), 프로세스 사이
잠금(``.lock``) 아래 읽고 · 더하고 · 쓴다. 한도에 닿으면 :class:`KrxDailyLimitReached` 를 던지고 부르지 않는다(예약도 남기지 않음).

``<state>`` = env ``DATA_STATE_DIR`` (시험은 conftest 가 임시 폴더로), 없으면 저장소의 ``data/state``(이 파일 기준 — 같은 설치의
모든 job 이 같은 원장). job 자신의 더 작은 예산(옵션 체인 3,000 [U])은 그 job 의 원장이 따로 지킨다 — 이 원장은 키 전체의 상한.
"""

from __future__ import annotations

import contextlib
import hashlib
import os
import sys
import time
from collections.abc import Callable, Iterator
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import IO

from ...fsio import atomic_write_json, read_json
from ..base import ProviderError

#: KRX 약관 제8조④ — 키 하나 · 하루 호출 상한.
KRX_KEY_DAILY_LIMIT = 10_000
#: 원장 문서 schema.
SHARED_LEDGER_SCHEMA = "krx_openapi_key_calls.v1"
#: 지난 날은 이만큼만 남긴다.
KEEP_DAYS = 30
#: 다른 프로세스가 잠금을 쥐고 있을 때 기다리는 최대 시간(초).
LOCK_WAIT_S = 10.0

_KST = timezone(timedelta(hours=9))
_REPO = Path(__file__).resolve().parents[4]


class KrxDailyLimitReached(ProviderError):
    """키의 오늘(KST) 호출이 :data:`KRX_KEY_DAILY_LIMIT` 에 닿음 — 부르지 않았다."""


def kst_day(at_ns: int) -> str:
    """KST 날짜(약관 제8조④ 의 하루)."""
    return datetime.fromtimestamp(at_ns / 1_000_000_000, _KST).date().isoformat()


def key_fingerprint(api_key: str) -> str:
    """원장 파일 이름의 키 지문(키 sha256 앞 12자) — 키를 되살릴 수 없다."""
    return hashlib.sha256(api_key.encode("utf-8")).hexdigest()[:12]


def state_dir() -> Path:
    """원장의 state 폴더(module doc)."""
    configured = os.environ.get("DATA_STATE_DIR", "").strip()
    return Path(configured) if configured else _REPO / "data" / "state"


def ledger_path(api_key: str, root: Path | None = None) -> Path:
    return (root or state_dir()) / "krx_openapi" / f"calls.{key_fingerprint(api_key)}.json"


@contextlib.contextmanager
def _locked(path: Path) -> Iterator[None]:
    """``<원장>.lock`` 의 프로세스 사이 배타 잠금(최대 :data:`LOCK_WAIT_S` 초 기다림)."""
    lock = path.with_suffix(".lock")
    lock.parent.mkdir(parents=True, exist_ok=True)
    handle: IO[str] = open(lock, "a+", encoding="utf-8")  # noqa: SIM115 — 잠금 동안 열어 둔다
    try:
        deadline = time.monotonic() + LOCK_WAIT_S
        while not _try_lock(handle):
            if time.monotonic() > deadline:
                raise ProviderError(f"KRX 호출 원장 잠금을 {LOCK_WAIT_S:.0f}초 안에 얻지 못함 — {lock}")
            time.sleep(0.05)
        try:
            yield
        finally:
            _unlock(handle)
    finally:
        handle.close()


def _try_lock(handle: IO[str]) -> bool:
    if sys.platform == "win32":
        import msvcrt

        try:
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            return True
        except OSError:
            return False
    import fcntl

    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        return True
    except OSError:
        return False


def _unlock(handle: IO[str]) -> None:
    if sys.platform == "win32":
        import msvcrt

        with contextlib.suppress(OSError):
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
        return
    import fcntl

    with contextlib.suppress(OSError):
        fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


def reserve(
    api_key: str,
    endpoint: str,
    *,
    now_ns: Callable[[], int] = time.time_ns,
    root: Path | None = None,
    limit: int = KRX_KEY_DAILY_LIMIT,
) -> int:
    """오늘(KST) 이 키의 호출 하나를 예약하고 쓴다 — 예약 뒤의 오늘 사용량. 한도면 쓰지 않고 :class:`KrxDailyLimitReached`.

    원장이 다른 문서이거나 읽히지 않으면 :class:`ProviderError` (세지 못하는 호출은 하지 않는다 — 상한을 지킬 수 없으므로)."""
    path = ledger_path(api_key, root)
    with _locked(path):
        document = read_json(path) if path.exists() else None
        if path.exists() and (not isinstance(document, dict) or document.get("schema") != SHARED_LEDGER_SCHEMA):
            raise ProviderError(f"KRX 호출 원장을 읽을 수 없거나 다른 문서임 — 세지 못하는 호출은 하지 않음: {path}")
        calls = {str(k): int(v) for k, v in ((document or {}).get("calls_by_kst_day") or {}).items()}
        day = kst_day(int(now_ns()))
        used = calls.get(day, 0)
        if used + 1 > limit:
            raise KrxDailyLimitReached(
                f"KRX Open API 키의 오늘({day} KST) 호출 {used}/{limit}회 — 약관 제8조④ 상한, {endpoint} 를 부르지 않음"
            )
        calls[day] = used + 1
        keep = sorted(calls)[-KEEP_DAYS:]
        atomic_write_json(
            path,
            {
                "schema": SHARED_LEDGER_SCHEMA,
                "scope": "KRX Open API 키 하나 — 그 키를 쓰는 모든 job 의 호출(fetch_block)",
                "key_fingerprint": key_fingerprint(api_key),
                "limit_per_kst_day": limit,
                "calls_by_kst_day": {d: calls[d] for d in keep},
            },
        )
        return calls[day]


def used_today(api_key: str, *, now_ns: Callable[[], int] = time.time_ns, root: Path | None = None) -> int:
    """오늘(KST) 이 키의 사용량(원장이 없으면 0)."""
    path = ledger_path(api_key, root)
    document = read_json(path) if path.exists() else None
    if not isinstance(document, dict):
        return 0
    return int((document.get("calls_by_kst_day") or {}).get(kst_day(int(now_ns())), 0))
