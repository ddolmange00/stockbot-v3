from __future__ import annotations

import sys
import threading
import time
from pathlib import Path

import pytest

from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock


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


# ── A1(S2) 회귀: seed-write 가 경합 처리 밖이면 PermissionError 가 호출부로 샌다 ─────────────
# 재현: 빈 lock 파일의 byte 0 을 다른 writer 가 이미 잡고 있는 창(그 writer 가 seed 를 쓰기 전/직후에
# 우리가 tell()==0 을 읽은 경우) — 우리 쪽 seed-write 가 EACCES 로 거부된다. 수정 전에는 그 예외가
# ``try_lock_exclusive`` 밖으로 나가 ``ScenarioQueueStore._guard`` 의 ``except OSError`` 가 삼키고
# 인스턴스별 RLock 으로 degrade → 같은 프로세스 3 writer 의 read-modify-write 가 직렬화되지 않아
# enqueue lost-update 가 났다(실측: 20라운드×100 enqueue 중 3라운드 degrade·3건 유실).
def _hold_empty_region(path: Path):
    """빈 파일의 byte 0 을 seed 없이 직접 잠근다(= 상대 writer 가 락만 잡은 상태 재현)."""
    import msvcrt

    handle = path.open("a+", encoding="utf-8")
    handle.seek(0)
    msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
    return handle


@pytest.mark.skipif(sys.platform != "win32", reason="Windows byte-range lock contention")
def test_seed_write_contention_returns_false_instead_of_raising(tmp_path: Path) -> None:
    path = tmp_path / "scenario_queue.lock"
    path.touch()  # 0바이트 → seed-write 경로 진입
    held = _hold_empty_region(path)
    try:
        with path.open("a+", encoding="utf-8") as contender:
            assert path.stat().st_size == 0  # 전제: 아직 아무도 seed 하지 않았다
            assert try_lock_exclusive(contender, nonblocking=True) is False
    finally:
        unlock(held)
        held.close()


@pytest.mark.skipif(sys.platform != "win32", reason="Windows byte-range lock contention")
def test_seed_write_contention_blocks_then_acquires(tmp_path: Path) -> None:
    """blocking 계약: seed-write 경합도 '락 경합'과 같은 갈래여서 기다렸다가 획득해야 한다."""
    path = tmp_path / "scenario_queue.lock"
    path.touch()
    held = _hold_empty_region(path)
    releaser = threading.Thread(target=lambda: (time.sleep(0.15), unlock(held)))
    releaser.start()
    started = time.monotonic()
    try:
        with path.open("a+", encoding="utf-8") as waiting:
            assert try_lock_exclusive(waiting, nonblocking=False)
            assert time.monotonic() - started >= 0.1
            unlock(waiting)
    finally:
        releaser.join(timeout=2)
        held.close()


@pytest.mark.skipif(sys.platform != "win32", reason="Windows byte-range lock contention")
def test_concurrent_first_lock_on_empty_file_never_escapes(tmp_path: Path) -> None:
    """두 스레드가 같은 빈 lock 파일에서 동시에 첫 락을 잡아도 예외 유출 0 · 상호배제 유지."""
    escaped: list[str] = []
    both_at_once: list[int] = []

    def worker(path: Path, barrier: threading.Barrier, live: list[int], guard: threading.Lock) -> None:
        try:
            with path.open("a+", encoding="utf-8") as handle:
                barrier.wait()
                if try_lock_exclusive(handle, nonblocking=True):
                    with guard:
                        live.append(1)
                        holders = len(live)
                    if holders > 1:
                        both_at_once.append(holders)
                    time.sleep(0.005)
                    with guard:
                        live.pop()
                    unlock(handle)
        except Exception as exc:
            escaped.append(f"{type(exc).__name__}: {exc}")

    for trial in range(40):
        path = tmp_path / f"round_{trial}.lock"
        path.touch()
        barrier = threading.Barrier(2)
        live: list[int] = []
        guard = threading.Lock()
        threads = [
            threading.Thread(target=worker, args=(path, barrier, live, guard)) for _ in range(2)
        ]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join(timeout=5)

    assert escaped == []
    assert both_at_once == []
