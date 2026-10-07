"""State-file producer harness — the jobs that write a JSON document the desk or the host reads
(``ingest_ownership`` · ``ingest_acc_inputs``) rather than a lake partition.

Contract every such job keeps (`python/stockbot_io/README.md` 경계):

* **판단 권한 0.** 원문을 사실 행으로 옮기고 원자적으로 쓴다. 선정·사이징·주문 없음, 런타임·집행 DB 무접촉.
* **자격은 이름으로만.** ``--env-file`` 을 주면 **그 파일에서 job 이 필요한 이름만** 읽는다
  (:func:`read_env_file`). 값은 로그·출력·산출물 어디에도 없다. 주문 키(``KIS_APP_KEY`` 등)는 이름
  목록에 없으므로 프로세스에 들어오지 않는다.
* **원자 쓰기.** 같은 디렉터리 임시 파일 + ``os.replace`` (:func:`atomic_write_json`). 읽는 쪽
  (``stock-surface`` · ``stock-runtime``)은 파일을 통째로 읽고 닫는다.
* **한 번에 하나.** OS 잠금(``<state>/data_jobs/<job>-<market>.lock``) — 겹친 실행은 기록하고 종료코드 0.
* **보이는 로그.** ``<state>/logs/<job>/<UTC 날짜>.log`` 에 줄마다 UTC 시각, 같은 줄을 표준 출력에.

종료코드: 0 = 완료(또는 겹친 실행이라 건너뜀) · 1 = 사용법·자격 파일 · 2 = provider 실패(다음 실행에 다시,
이전 산출물은 그대로 둔다) · 3 = 쓰기 실패.
"""

from __future__ import annotations

import contextlib
import os
import re
import sys
from collections.abc import Callable, Iterator, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import IO

from ..fsio import atomic_write_json

EXIT_OK = 0
EXIT_USAGE = 1
EXIT_PROVIDER = 2
EXIT_WRITE = 3


def read_env_file(path: Path, names: Sequence[str]) -> dict[str, str]:
    """``KEY=VALUE`` 줄에서 ``names`` 에 있는 이름만. 따옴표 한 겹은 벗긴다. 값은 돌려주기만 한다."""
    wanted = set(names)
    found: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        text = line.strip()
        if not text or text.startswith("#") or "=" not in text:
            continue
        if text.startswith("export "):
            text = text[len("export ") :].lstrip()
        key, _, value = text.partition("=")
        key = key.strip()
        if key not in wanted:
            continue
        value = value.strip()
        if value[:1] in ("'", '"') and value.find(value[0], 1) > 0:
            # A quoted value ends at its closing quote; anything after it is a comment.
            value = value[1 : value.find(value[0], 1)]
        else:
            # dotenv: an unquoted value ends where whitespace + `#` starts a trailing comment
            # (the key sent with its comment attached is what DART refused as status 100).
            value = re.split(r"\s+#", value, maxsplit=1)[0].rstrip()
        found[key] = value
    return found


def named_value(name: str, env_file: Path | None, environ: Mapping[str, str] | None = None) -> str:
    """``name`` 의 값: 프로세스 환경 먼저, ``env_file`` 에 그 이름이 있으면 그것이 덮는다(``ingest_ownership``
    과 같은 규칙 — SEC 연락처 UA 는 사용자 환경에 있고 trade.env 에는 없다). 없으면 빈 문자열.
    파일을 못 읽으면 ``OSError`` 를 그대로 올린다."""
    value = (os.environ if environ is None else environ).get(name, "")
    if env_file is not None:
        value = read_env_file(env_file, [name]).get(name, value)
    return value.strip()


class JobLog:
    """줄마다 UTC 시각을 붙여 ``<state>/logs/<job>/<UTC 날짜>.log`` 에 추가하고 표준 출력에도 낸다."""

    def __init__(self, state_dir: Path, job: str, now_ns: Callable[[], int]) -> None:
        self._now_ns = now_ns
        day = datetime.fromtimestamp(now_ns() / 1e9, UTC).date().isoformat()
        self.path = Path(state_dir) / "logs" / job / f"{day}.log"

    def __call__(self, message: str) -> None:
        stamp = datetime.fromtimestamp(self._now_ns() / 1e9, UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
        lines = [f"{stamp} {part}" for part in message.rstrip("\n").splitlines() or [""]]
        text = "\n".join(lines)
        print(text, flush=True)
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            with open(self.path, "a", encoding="utf-8") as handle:
                handle.write(text + "\n")
        except OSError as exc:  # 표준 출력 사본은 남는다 — 로그 실패로 job 을 실패시키지 않는다
            print(f"{stamp} log write failed ({type(exc).__name__}) — {self.path}", flush=True)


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


@contextlib.contextmanager
def single_run(state_dir: Path, name: str) -> Iterator[bool]:
    """``<state>/data_jobs/<name>.lock`` 를 쥔 동안 True, 다른 실행이 쥐고 있으면 False.

    OS 잠금이라 죽은 실행의 잠금은 커널이 푼다(남은 파일은 무해하다).
    """
    path = Path(state_dir) / "data_jobs" / f"{name}.lock"
    path.parent.mkdir(parents=True, exist_ok=True)
    handle: IO[str] = open(path, "a+", encoding="utf-8")  # noqa: SIM115 — 실행 동안 쥔다
    try:
        held = _try_lock(handle)
        try:
            yield held
        finally:
            if held:
                _unlock(handle)
    finally:
        handle.close()


__all__ = [
    "EXIT_OK",
    "EXIT_PROVIDER",
    "EXIT_USAGE",
    "EXIT_WRITE",
    "JobLog",
    "atomic_write_json",
    "read_env_file",
    "single_run",
]
