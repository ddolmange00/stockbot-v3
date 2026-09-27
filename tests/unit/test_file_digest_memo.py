"""A remembered digest answers only the same file (path, size, mtime) and only for a bounded time."""
from __future__ import annotations

import hashlib
import os

from stockbot.shared.utils.file_digest_memo import remembered_sha256


def test_same_file_within_the_window_is_not_read_again(tmp_path) -> None:
    target = tmp_path / "index.sqlite"
    target.write_bytes(b"generation index")
    memo = tmp_path / "memo" / "digests.sqlite3"
    calls: list[str] = []
    now = [1_000.0]

    def compute(path):
        calls.append(str(path))
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def digest():
        return remembered_sha256(
            target, memo_path=memo, max_age_s=100.0, compute=compute, clock=lambda: now[0]
        )

    expected = hashlib.sha256(b"generation index").hexdigest()
    assert digest() == expected and len(calls) == 1
    now[0] += 50
    assert digest() == expected and len(calls) == 1         # remembered (another process, same day)
    now[0] += 60
    assert digest() == expected and len(calls) == 2         # older than the window → hashed again

    target.write_bytes(b"generation index, rewritten")      # a different file state
    os.utime(target, ns=(target.stat().st_atime_ns, target.stat().st_mtime_ns + 1_000))
    assert digest() == hashlib.sha256(b"generation index, rewritten").hexdigest()
    assert len(calls) == 3


def test_an_unusable_memo_only_means_hashing(tmp_path) -> None:
    target = tmp_path / "index.sqlite"
    target.write_bytes(b"x")
    memo = tmp_path / "memo.sqlite3"
    memo.write_bytes(b"not a database")
    assert remembered_sha256(target, memo_path=memo) == hashlib.sha256(b"x").hexdigest()
