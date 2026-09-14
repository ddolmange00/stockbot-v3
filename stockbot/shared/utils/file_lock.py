"""Cross-platform exclusive file lock (POSIX fcntl · Windows msvcrt).

Used by single-writer workers and surface writers so a second process cannot
quietly share a critical section. On both platforms the OS releases the lock
when the process exits (or the handle is closed).

Windows contention (EACCES / ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION) NEVER escapes this
module: it is reported through the documented return contract (``False`` for ``nonblocking=True``,
keep waiting for ``nonblocking=False``).  Anything else · a genuinely broken path, a read-only
handle · still raises.  See :func:`_seed_lock_region` for why that separation is load-bearing.
"""
from __future__ import annotations

import errno
import os
import sys
import time
from typing import IO

_WINDOWS_LOCK_RETRY_SEC = 0.05
_WINDOWS_CONTENTION_ERRNOS = frozenset({errno.EACCES, errno.EAGAIN, errno.EDEADLK})
# ERROR_ACCESS_DENIED / ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION · the same contention class
# the S10-c ``atomic_json`` retry recognises (``_TRANSIENT_WINERRORS`` there); repeated as a literal
# so this base utility keeps importing nothing from the project.
_WINDOWS_CONTENTION_WINERRORS = frozenset({5, 32, 33})
# Bounded budget for the one-off seed byte (see ``_seed_lock_region``).  The region only has to be
# created ONCE per lock file and every attempt re-checks the size, so a competing writer that seeds
# it first ends the loop immediately.  6 attempts · 0.01*2^n backoff -> <0.32s worst case (same
# shape/params as the S10-c contention retry; UNMEASURED_PRIOR · no contention-duration sample).
_SEED_RETRY_ATTEMPTS = 6
_SEED_RETRY_BASE_SEC = 0.01


def _is_windows_contention(exc: OSError) -> bool:
    """Is *exc* the Windows sharing/lock-denied class (i.e. another writer owns the region)?"""
    if isinstance(exc, PermissionError):
        return True
    if exc.errno in _WINDOWS_CONTENTION_ERRNOS:
        return True
    return getattr(exc, "winerror", None) in _WINDOWS_CONTENTION_WINERRORS


def _seed_lock_region(handle: IO[str] | IO[bytes]) -> bool:
    """Ensure byte 0 exists so ``msvcrt.locking`` has a region.  True = ready, False = contended.

    WHY THIS IS ITS OWN FUNCTION (A1, S2): the seed write used to sit OUTSIDE the contention
    handling.  While another writer holds byte 0 of a still-empty lock file the write is refused
    with EACCES, that ``PermissionError`` escaped ``try_lock_exclusive`` entirely, and
    ``ScenarioQueueStore._guard``'s ``except OSError`` swallowed it into a per-instance ``RLock``
    degrade · so the runner's three same-process queue writers stopped being serialised (measured
    on this machine: 3 of 20 rounds x 100 concurrent enqueues degraded, 3 records lost).

    The write goes through the raw fd on purpose.  A denied buffered ``handle.write``/``flush``
    KEEPS the byte in the Python buffer and re-raises on the next ``seek``/``close``, outside any
    guard (observed while writing the regression test).  ``os.write`` either lands or fails clean.
    """
    fd = handle.fileno()
    for attempt in range(_SEED_RETRY_ATTEMPTS):
        try:
            if os.fstat(fd).st_size >= 1:
                return True
            os.lseek(fd, 0, os.SEEK_END)
            os.write(fd, b"\0")
            return True
        except OSError as exc:
            if not _is_windows_contention(exc):
                raise
            if attempt == _SEED_RETRY_ATTEMPTS - 1:
                return False
            time.sleep(_SEED_RETRY_BASE_SEC * (2 ** attempt))
    return False  # pragma: no cover - loop always returns inside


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
        while True:
            if _seed_lock_region(handle):
                handle.seek(0)
                try:
                    msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
                    return True
                except OSError as exc:
                    if nonblocking:
                        return False
                    if exc.errno not in _WINDOWS_CONTENTION_ERRNOS:
                        raise
            elif nonblocking:
                # A denied seed means another writer already owns byte 0 · the same answer the lock
                # attempt would give, so it takes the same documented exit (never an escape).
                return False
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
