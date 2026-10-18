"""The SEC request pace every SEC client of this user shares, across processes.

SEC's fair-access limit (10 requests a second for the host) is one budget for every SEC reader on the desk PC:
the Rust ``stock-filings`` readers (``stock_filings::sec_facts::Throttle``, rust/stock-filings/src/sec_facts.rs),
the legacy ``stockbot.markets.us.sources.sec_edgar_client`` and ``SecClient`` here (the ACC inputs, the ownership
producer, the 8-K poller). Each used to pace only itself, so two of them at once asked faster than the host allows.
This is the protocol the other two keep, byte for byte, so the three interlock:

* **Place** - ``<temporary directory>/stockbot-sec-edgar-<scope>/``: scope = the uid on POSIX, ``user`` on Windows
  (the Rust reader always names ``user``, the scope Python names on Windows - the desk PC's one folder).
* **Lock** - ``request-rate.lock``: an exclusive lock on its first byte (written as one 0 byte when the file is
  empty), through ``stockbot.shared.utils.file_lock``; the Rust reader locks the whole file, which overlaps it.
  Threads of one process queue on a thread lock first (a Windows file-lock waiter polls every 50 ms).
* **Record** - ``request-rate.json``: ``{"last_request_epoch": <Unix seconds>, "schema": "sec_request_throttle.v1"}``.
* **Under the lock** - read the record: none = start now; unreadable, another schema, not a finite number (a bool
  is not one), or a time ahead of the clock = wait one whole interval (fail closed - never a burst); else wait out
  ``interval`` from the last start. Then record the clock (a temporary ``request-rate.json.<pid>.tmp`` beside it,
  then replaced) and unlock: the request starts after that.
* **Interval** - 0.1 s (``SHARED_INTERVAL_S``, the Rust ``MIN_INTERVAL``).
* **Clock** - the precise system clock, as the Rust reader's ``SystemTime::now`` (``GetSystemTimePreciseAsFileTime``
  on Windows, what Python 3.13's ``time.time`` reads): Python 3.12's ``time.time`` on Windows steps up to 15.6 ms
  (measured on the desk PC), and a start recorded a step early lets the next reader start a step early.

The record holds one epoch - no request, no User-Agent, no credential.
"""

from __future__ import annotations

import json
import math
import os
import sys
import tempfile
import threading
import time
from collections.abc import Callable
from pathlib import Path

from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

THROTTLE_SCHEMA = "sec_request_throttle.v1"
#: One request start per 100 ms across every SEC client of this user (the Rust ``sec_facts::MIN_INTERVAL``).
SHARED_INTERVAL_S = 0.1
_SCOPE = str(os.getuid()) if hasattr(os, "getuid") else "user"


def _precise_wall_clock() -> Callable[[], float]:
    """Unix seconds from the precise system clock (module doc, "Clock")."""
    if sys.platform != "win32" or sys.version_info >= (3, 13):
        return time.time
    import ctypes

    precise = ctypes.windll.kernel32.GetSystemTimePreciseAsFileTime
    # 100 ns ticks since 1601-01-01 UTC; FILETIME is two little-endian DWORDs, the layout of one 64-bit integer.
    epoch_ticks = 116_444_736_000_000_000

    def clock() -> float:
        ticks = ctypes.c_ulonglong()
        precise(ctypes.byref(ticks))
        return (ticks.value - epoch_ticks) / 10_000_000

    return clock


#: The clock the pace reads and records (and the tests compare requests against).
wall_clock: Callable[[], float] = _precise_wall_clock()


def shared_root() -> Path:
    """The folder the lock and the record live in (the Rust ``Throttle::shared`` one on Windows)."""
    return Path(tempfile.gettempdir()) / f"stockbot-sec-edgar-{_SCOPE}"


class SharedSecPace:
    """One SEC request start per ``interval_s`` across processes (module doc)."""

    def __init__(
        self,
        root: str | Path,
        *,
        interval_s: float = SHARED_INTERVAL_S,
        clock: Callable[[], float] = wall_clock,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        if not math.isfinite(interval_s) or interval_s <= 0:
            raise ValueError("SEC pace interval_s must be finite and > 0")
        self.lock_path = Path(root) / "request-rate.lock"
        self.state_path = Path(root) / "request-rate.json"
        self._interval = float(interval_s)
        self._clock = clock
        self._sleep = sleep
        self._thread_lock = threading.Lock()

    def wait(self) -> float:
        """Blocks until a request may start, records its start and returns it (Unix seconds)."""
        with self._thread_lock:
            self.lock_path.parent.mkdir(parents=True, exist_ok=True)
            with self.lock_path.open("a+b") as handle:
                try_lock_exclusive(handle, nonblocking=False)
                try:
                    return self._pace()
                finally:
                    unlock(handle)

    def _last(self) -> float | None:
        """The last recorded start; ``-inf`` with no record; ``None`` when it cannot be read."""
        try:
            raw = self.state_path.read_bytes()
        except FileNotFoundError:
            return -math.inf
        except OSError:
            return None
        try:
            record = json.loads(raw.decode("utf-8"))
        except ValueError:  # not UTF-8, or not JSON
            return None
        if not isinstance(record, dict) or record.get("schema") != THROTTLE_SCHEMA:
            return None
        value = record.get("last_request_epoch")
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            return None
        value = float(value)
        return value if math.isfinite(value) else None

    def _pace(self) -> float:
        last = self._last()
        if last is None:
            wait = self._interval
        else:
            elapsed = self._clock() - last
            wait = self._interval if elapsed < 0 else self._interval - elapsed
        if wait > 0:
            self._sleep(wait)
        stamp = self._clock()
        record = {"last_request_epoch": stamp, "schema": THROTTLE_SCHEMA}
        temporary = self.state_path.with_name(f"{self.state_path.name}.{os.getpid()}.tmp")
        temporary.write_text(json.dumps(record, separators=(",", ":")) + "\n", encoding="utf-8")
        os.replace(temporary, self.state_path)
        return stamp


_DEFAULT_LOCK = threading.Lock()
_DEFAULT: SharedSecPace | None = None


def default_shared_pace() -> SharedSecPace:
    """The pace of :func:`shared_root` (one per process)."""
    global _DEFAULT
    with _DEFAULT_LOCK:
        if _DEFAULT is None:
            _DEFAULT = SharedSecPace(shared_root())
        return _DEFAULT


__all__ = [
    "SHARED_INTERVAL_S",
    "THROTTLE_SCHEMA",
    "SharedSecPace",
    "default_shared_pace",
    "shared_root",
    "wall_clock",
]
