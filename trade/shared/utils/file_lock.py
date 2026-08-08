"""Cross-platform exclusive file lock (POSIX fcntl · Windows msvcrt).

Used by single-writer workers and surface writers so a second process cannot
quietly share a critical section. On both platforms the OS releases the lock
when the process exits (or the handle is closed).
"""
from __future__ import annotations

import sys
from typing import IO


def try_lock_exclusive(handle: IO[str] | IO[bytes], *, nonblocking: bool = True) -> bool:
    """Try to take an exclusive lock on *handle*. Return True on success.

    nonblocking=True: return False immediately if another process holds the lock.
    nonblocking=False: block until the lock is available (then always return True
    unless the OS rejects the call with a non-contention error, which raises).
    """
    fd = handle.fileno()
    if sys.platform == "win32":
        import msvcrt

        # msvcrt locks a byte range; the region must exist. Ensure ≥1 byte then lock
        # position 0. LK_NBLCK raises OSError when contended.
        mode = msvcrt.LK_NBLCK if nonblocking else msvcrt.LK_LOCK
        try:
            handle.seek(0, 2)
            if handle.tell() < 1:
                handle.write("\0" if "b" not in getattr(handle, "mode", "") else b"\0")  # type: ignore[arg-type]
                handle.flush()
            handle.seek(0)
            msvcrt.locking(fd, mode, 1)
            return True
        except OSError:
            if nonblocking:
                return False
            raise
    import fcntl

    flags = fcntl.LOCK_EX | (fcntl.LOCK_NB if nonblocking else 0)
    try:
        fcntl.flock(fd, flags)
        return True
    except OSError:
        if nonblocking:
            return False
        raise


def unlock(handle: IO[str] | IO[bytes]) -> None:
    """Release a previously acquired exclusive lock. Best-effort on Windows."""
    fd = handle.fileno()
    if sys.platform == "win32":
        import msvcrt

        try:
            handle.seek(0)
            msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
        except OSError:
            return
        return
    import fcntl

    try:
        fcntl.flock(fd, fcntl.LOCK_UN)
    except OSError:
        return
