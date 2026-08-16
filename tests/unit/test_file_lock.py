from __future__ import annotations

import sys
import threading
import time
from pathlib import Path

import pytest
from trade.shared.utils.file_lock import try_lock_exclusive, unlock


@pytest.mark.skipif(sys.platform != "win32", reason="Windows CRT regression")
def test_windows_blocking_lock_waits_past_contention_instead_of_raising(tmp_path: Path) -> None:
    path = tmp_path / "surface.lock"
    with path.open("a+", encoding="utf-8") as held, path.open("a+", encoding="utf-8") as waiting:
        assert try_lock_exclusive(held, nonblocking=True)

        releaser = threading.Thread(target=lambda: (time.sleep(0.15), unlock(held)))
        releaser.start()
        started = time.monotonic()
        try:
            assert try_lock_exclusive(waiting, nonblocking=False)
            assert time.monotonic() - started >= 0.1
        finally:
            unlock(waiting)
            releaser.join(timeout=2)


@pytest.mark.skipif(sys.platform != "win32", reason="Windows CRT regression")
def test_windows_nonblocking_lock_still_returns_false_immediately(tmp_path: Path) -> None:
    path = tmp_path / "surface.lock"
    with path.open("a+", encoding="utf-8") as held, path.open("a+", encoding="utf-8") as contender:
        assert try_lock_exclusive(held, nonblocking=True)
        started = time.monotonic()
        try:
            assert try_lock_exclusive(contender, nonblocking=True) is False
            assert time.monotonic() - started < 0.1
        finally:
            unlock(held)
