"""원자 JSON 쓰기 — 상태 파일 생산자(job)와 그 캐시가 같이 쓴다."""

from __future__ import annotations

import contextlib
import json
import os
import tempfile
from pathlib import Path
from typing import Any


def atomic_write_json(path: Path, document: Any) -> None:
    """``path`` 를 같은 디렉터리 임시 파일 + ``os.replace`` 로 바꾼다(키 정렬 · UTF-8 · 끝 줄바꿈)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    data = (json.dumps(document, ensure_ascii=False, sort_keys=True, indent=1) + "\n").encode(
        "utf-8"
    )
    fd, tmp = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, path)
    except BaseException:
        with contextlib.suppress(OSError):
            os.unlink(tmp)
        raise


def read_json(path: Path) -> Any | None:
    """읽을 수 없거나 JSON 이 아니면 None(캐시 미스)."""
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


__all__ = ["atomic_write_json", "read_json"]
