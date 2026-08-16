"""Cross-platform exclusive file lock (POSIX fcntl · Windows msvcrt).

Used by single-writer workers and surface writers so a second process cannot
quietly share a critical section. On both platforms the OS releases the lock
when the process exits (or the handle is closed).
"""
from __future__ import annotations

import errno
import sys
import time
from typing import IO

_WINDOWS_LOCK_RETRY_SEC = 0.05
_WINDOWS_CONTENTION_ERRNOS = frozenset({errno.EACCES, errno.EAGAIN, errno.EDEADLK})


def try_lock_exclusive(handle: IO[str] | IO[bytes], *, nonblocking: bool = True) -> bool:
    """Try to take an exclusive lock on *handle*. Return True on success.

    nonblocking=True: return False immediately if another process holds the lock.
    nonblocking=False: block until the lock is available (then always return True
    unless the OS rejects the call with a non-contention error, which raises).
    """
    fd = handle.fileno()
    if sys.platform == "win32":
        import msvcrt

        # ``LK_LOCK`` is documented as blocking, but CPython's Windows CRT retries only ten
        # times and then raises EDEADLK (normally after ~9 seconds).  A legitimate writer that
        # takes longer therefore used to turn Surface projection contention into an analysis
        # provider failure.  Build a true blocking contract from immediate attempts instead.
        handle.seek(0, 2)
        if handle.tell() < 1:
            handle.write("\0" if "b" not in getattr(handle, "mode", "") else b"\0")  # type: ignore[arg-type]
            handle.flush()
        while True:
            handle.seek(0)
            try:
                msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
                return True
            except OSError as exc:
                if nonblocking:
                    return False
                if exc.errno not in _WINDOWS_CONTENTION_ERRNOS:
                    raise
                time.sleep(_WINDOWS_LOCK_RETRY_SEC)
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
