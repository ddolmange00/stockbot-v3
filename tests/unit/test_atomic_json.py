"""Tests for engine/shared/utils/atomic_json.py."""
import json
import os
import stat
import threading

import pytest

from stockbot.shared.utils import atomic_json
from stockbot.shared.utils.atomic_json import (
    AtomicWriteError,
    JsonStateRead,
    TransientAccessError,
    append_jsonl,
    read_json,
    read_json_or_none,
    read_json_state,
    read_jsonl,
    write_json,
)


def hold_windows_exclusive(path):
    """Open *path* with dwShareMode=0 (the real Windows contention producer) and return a closer.

    This is what an antivirus scan, an indexer or a reader without full sharing does to a state
    file: every other ``open()``/``os.replace()`` on that path is refused with EACCES until the
    handle is closed. Reproducing it with the OS (not a monkeypatched raise) is what proves the
    retry actually clears the failure the 9/4 runner log recorded.
    """
    import ctypes
    from ctypes import wintypes

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.CreateFileW.restype = wintypes.HANDLE
    k32.CreateFileW.argtypes = [
        wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
        wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE,
    ]
    handle = k32.CreateFileW(str(path), 0x80000000, 0, None, 3, 0x80, None)  # GENERIC_READ, share 0
    assert handle != -1, f"CreateFileW failed: {ctypes.get_last_error()}"

    def close():
        k32.CloseHandle(handle)

    return close


windows_only = pytest.mark.skipif(
    os.name != "nt", reason="Windows-only sharing-violation class (POSIX has no share modes)"
)

# ---------------------------------------------------------------------------
# write_json / read_json
# ---------------------------------------------------------------------------

class TestWriteReadJson:
    def test_roundtrip(self, tmp_path):
        dest = tmp_path / "out.json"
        data = {"key": "value", "num": 42}
        write_json(dest, data)
        result = read_json(dest)
        assert result == data

    @pytest.mark.skipif(os.name == "nt", reason="Windows ACLs do not expose POSIX 0600 mode bits")
    def test_written_file_is_0600_secret_at_rest(self, tmp_path):
        """SH-6.5: write_json 산출물은 0600(소유자 전용)이어야 한다.

        atomic write 는 KIS 토큰 캐시(access_token = 비밀)를 영속하는 primitive다 —
        group/other 가 읽으면 비밀 누출. mkstemp(0600) + os.replace 가 이를 보장하지만
        문서화된 계약이 없어 아무도 잠그지 않았다. atomic_json 을 chmod 0644 나 비-mkstemp
        경로로 리팩터하면 토큰이 조용히 world-readable 가 되는 회귀를 이 테스트가 잡는다."""
        dest = tmp_path / "secret.json"
        write_json(dest, {"access_token": "SECRET"})
        mode = stat.S_IMODE(os.stat(dest).st_mode)
        assert mode == 0o600, f"expected 0600, got {oct(mode)}"
        assert not (mode & (stat.S_IRGRP | stat.S_IROTH | stat.S_IWGRP | stat.S_IWOTH))

    @pytest.mark.skipif(os.name == "nt", reason="Windows ACLs do not expose POSIX 0600 mode bits")
    def test_overwrite_preserves_0600(self, tmp_path):
        """덮어쓰기(os.replace)도 0600 유지 — 재발급 때마다 권한이 느슨해지지 않는다."""
        dest = tmp_path / "secret.json"
        write_json(dest, {"access_token": "A"})
        write_json(dest, {"access_token": "B"})
        assert stat.S_IMODE(os.stat(dest).st_mode) == 0o600

    def test_overwrites_existing(self, tmp_path):
        dest = tmp_path / "out.json"
        write_json(dest, {"v": 1})
        write_json(dest, {"v": 2})
        assert read_json(dest)["v"] == 2

    def test_creates_parent_dirs(self, tmp_path):
        dest = tmp_path / "a" / "b" / "c.json"
        write_json(dest, {"x": 1})
        assert dest.exists()

    def test_no_partial_write(self, tmp_path):
        dest = tmp_path / "out.json"
        write_json(dest, {"original": True})
        # No tmp file left behind after success
        tmp_files = list(tmp_path.glob("*.tmp"))
        assert tmp_files == []

    def test_unicode_preserved(self, tmp_path):
        dest = tmp_path / "unicode.json"
        data = {"name": "삼성전자", "emoji": "📈"}
        write_json(dest, data)
        result = read_json(dest)
        assert result["name"] == "삼성전자"

    def test_read_missing_raises(self, tmp_path):
        with pytest.raises(FileNotFoundError):
            read_json(tmp_path / "missing.json")

    def test_read_json_or_none_missing(self, tmp_path):
        result = read_json_or_none(tmp_path / "missing.json")
        assert result is None

    def test_read_json_or_none_present(self, tmp_path):
        dest = tmp_path / "f.json"
        write_json(dest, {"a": 1})
        assert read_json_or_none(dest) == {"a": 1}

    def test_indent_default(self, tmp_path):
        dest = tmp_path / "pretty.json"
        write_json(dest, {"a": 1})
        content = dest.read_text(encoding="utf-8")
        assert "\n" in content  # pretty-printed

    def test_windows_transient_replace_permission_is_retried(self, tmp_path, monkeypatch):
        dest = tmp_path / "retry.json"
        real_replace = atomic_json.os.replace
        calls = []
        sleeps = []

        def flaky_replace(source, target):
            calls.append((source, target))
            if len(calls) < 3:
                raise PermissionError("temporarily held by a Windows reader")
            real_replace(source, target)

        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
        monkeypatch.setattr(atomic_json.os, "replace", flaky_replace)
        monkeypatch.setattr(atomic_json.time, "sleep", sleeps.append)

        write_json(dest, {"status": "complete"})

        assert read_json(dest) == {"status": "complete"}
        assert len(calls) == 3
        assert sleeps == [0.01, 0.02]
        assert list(tmp_path.glob("*.tmp")) == []

    def test_windows_replace_retry_exhaustion_is_loud_and_cleans_temp(
        self, tmp_path, monkeypatch,
    ):
        dest = tmp_path / "blocked.json"
        calls = []

        def always_blocked(source, target):
            calls.append((source, target))
            raise PermissionError("destination remains locked")

        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
        monkeypatch.setattr(atomic_json.os, "replace", always_blocked)
        monkeypatch.setattr(atomic_json.time, "sleep", lambda _seconds: None)

        with pytest.raises(AtomicWriteError, match="destination remains locked"):
            write_json(dest, {"status": "blocked"})

        assert len(calls) == 6
        assert not dest.exists()
        assert list(tmp_path.glob("*.tmp")) == []


# ---------------------------------------------------------------------------
# S10-c: Windows file CONTENTION is not corruption.
# 9/4 실가동: 러너가 ``data/state/scenario_queue.json`` 을 읽다 [Errno 13] Permission denied 를 받고
# 그것을 "file corrupt" 로 분류 → 큐 판독 실패(surface_intake) + 감독 대상 크래시·재기동.
# 아래는 진짜 Windows 공유 위반(CreateFileW dwShareMode=0)으로 재현한 회귀 락이다.
# ---------------------------------------------------------------------------

class TestTransientAccessRetry:
    @windows_only
    def test_real_sharing_violation_on_read_is_retried_then_succeeds(self, tmp_path, monkeypatch):
        dest = tmp_path / "held.json"
        write_json(dest, {"records": [1, 2]})
        close = hold_windows_exclusive(dest)
        released = []

        def release_during_backoff(_seconds):
            if not released:          # 첫 백오프에서 보유 프로세스가 손을 뗀다(결정론적 재현)
                close()
                released.append(True)

        monkeypatch.setattr(atomic_json.time, "sleep", release_during_backoff)
        try:
            with pytest.raises(PermissionError):   # 재시도가 없다면 이것이 그대로 "corrupt" 가 됐다
                dest.open("r", encoding="utf-8").close()
            assert read_json(dest) == {"records": [1, 2]}
        finally:
            if not released:
                close()
        assert released == [True]

    @windows_only
    def test_real_sharing_violation_on_replace_is_retried_then_succeeds(
        self, tmp_path, monkeypatch,
    ):
        dest = tmp_path / "held.json"
        write_json(dest, {"v": 1})
        close = hold_windows_exclusive(dest)
        released = []

        def release_during_backoff(_seconds):
            if not released:
                close()
                released.append(True)

        monkeypatch.setattr(atomic_json.time, "sleep", release_during_backoff)
        try:
            write_json(dest, {"v": 2})
        finally:
            if not released:
                close()
        assert read_json(dest) == {"v": 2}
        assert released == [True]
        assert list(tmp_path.glob("*.tmp")) == []

    @windows_only
    def test_real_sharing_violation_on_state_read_is_retried_then_succeeds(
        self, tmp_path, monkeypatch,
    ):
        dest = tmp_path / "kill_switch.json"
        write_json(dest, {"active": False})
        close = hold_windows_exclusive(dest)
        released = []

        def release_during_backoff(_seconds):
            if not released:
                close()
                released.append(True)

        monkeypatch.setattr(atomic_json.time, "sleep", release_during_backoff)
        try:
            # 경합이 UNREADABLE 로 강등되면 kill switch 가 근거 없이 fail-safe ACTIVE 로 넘어간다.
            assert read_json_state(dest) == {"active": False}
        finally:
            if not released:
                close()

    def test_retry_exhaustion_raises_distinct_transient_reason(self, tmp_path, monkeypatch):
        dest = tmp_path / "locked.json"
        write_json(dest, {"v": 1})
        attempts = []

        def always_denied(*_args, **_kwargs):
            attempts.append(1)
            raise PermissionError(13, "held by another process")

        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
        monkeypatch.setattr(atomic_json.Path, "open", always_denied)
        monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)

        with pytest.raises(TransientAccessError, match="TRANSIENT_ACCESS_DENIED") as excinfo:
            read_json(dest)
        assert len(attempts) == atomic_json._ACCESS_RETRY_ATTEMPTS
        # 소진돼도 손상 어휘로 번지지 않는다 — 상위(scenario_queue)가 corrupt 로 부르지 못하게.
        assert "corrupt" not in str(excinfo.value)

    def test_state_read_exhaustion_is_unreadable_with_its_own_reason(
        self, tmp_path, monkeypatch, caplog,
    ):
        dest = tmp_path / "s.json"
        write_json(dest, {"active": True})
        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
        monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)
        monkeypatch.setattr(
            atomic_json.Path, "read_text",
            lambda *a, **k: (_ for _ in ()).throw(PermissionError(13, "still held")),
        )
        with caplog.at_level("WARNING"):
            out = read_json_state(dest)
        # UNREADABLE 은 fail-safe 게이트의 보수 방향(kill→ACTIVE·arm→disarmed)이라 유지하고,
        # 사유만 분리해 남긴다(§ JsonStateRead 주석의 계약).
        assert out is JsonStateRead.UNREADABLE
        record = next(r for r in caplog.records if r.msg == "json_state_read_transient_denied")
        assert record.reason == "TRANSIENT_ACCESS_DENIED"

    def test_corrupt_json_is_not_retried_and_stays_corrupt(self, tmp_path, monkeypatch):
        # 손상은 재시도 대상이 아니다 — 첫 시도에서 즉시 fail-loud(백오프 0회).
        dest = tmp_path / "bad.json"
        dest.write_text("{ not json", encoding="utf-8")
        sleeps = []
        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
        monkeypatch.setattr(atomic_json.time, "sleep", sleeps.append)
        with pytest.raises(json.JSONDecodeError):
            read_json(dest)
        assert read_json_state(dest) is JsonStateRead.UNREADABLE
        assert sleeps == []

    def test_missing_file_is_not_retried(self, tmp_path, monkeypatch):
        # FileNotFoundError 는 OSError 지만 경합이 아니다 — MISSING/즉시 raise 계약 불변.
        sleeps = []
        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
        monkeypatch.setattr(atomic_json.time, "sleep", sleeps.append)
        with pytest.raises(FileNotFoundError):
            read_json(tmp_path / "nope.json")
        assert read_json_state(tmp_path / "nope.json") is JsonStateRead.MISSING
        assert read_json_or_none(tmp_path / "nope.json") is None
        assert sleeps == []

    def test_posix_permission_error_is_not_retried(self, tmp_path, monkeypatch):
        # POSIX 에는 공유 위반 개념이 없다 — EACCES 는 진짜 권한 문제라 즉시 올린다(동작 불변).
        dest = tmp_path / "s.json"
        write_json(dest, {"v": 1})
        sleeps = []
        monkeypatch.setattr(atomic_json, "_IS_WINDOWS", False)
        monkeypatch.setattr(atomic_json.time, "sleep", sleeps.append)
        monkeypatch.setattr(
            atomic_json.Path, "open",
            lambda *a, **k: (_ for _ in ()).throw(PermissionError(13, "denied")),
        )
        with pytest.raises(PermissionError) as excinfo:
            read_json(dest)
        assert not isinstance(excinfo.value, TransientAccessError)
        assert sleeps == []

    def test_retry_budget_is_env_tunable(self, monkeypatch):
        monkeypatch.setenv("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS", "3")
        assert atomic_json._env_number("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS", 6) == 3.0
        monkeypatch.setenv("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS", "not-a-number")
        assert atomic_json._env_number("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS", 6) == 6.0
        monkeypatch.delenv("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS")
        assert atomic_json._env_number("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS", 6) == 6.0


# ---------------------------------------------------------------------------
# Atomic property: concurrent writes leave a valid file
# ---------------------------------------------------------------------------

class TestConcurrentWrites:
    def test_concurrent_writes_leave_valid_json(self, tmp_path):
        dest = tmp_path / "concurrent.json"
        errors = []

        def writer(i):
            try:
                write_json(dest, {"writer": i, "data": "x" * 1000})
            except Exception as exc:
                errors.append(exc)

        threads = [threading.Thread(target=writer, args=(i,)) for i in range(10)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()

        assert errors == [], f"write errors: {errors}"
        # File must be valid JSON after all concurrent writes
        result = read_json(dest)
        assert "writer" in result


# ---------------------------------------------------------------------------
# O-2(2026-07-19): 비유한 float 정규화 — NaN/Inf 가 무효 JSON 리터럴로 새어
# JS JSON.parse(대시보드 스냅샷 직독)를 통째로 깨뜨리던 latent 봉합.
# ---------------------------------------------------------------------------

class TestNonFiniteSanitize:
    @staticmethod
    def _payload() -> dict:
        return {
            "nan": float("nan"), "inf": float("inf"),
            "nested": {"neg_inf": float("-inf"), "keep": 1.5},
            "arr": [1.0, float("nan"), "s"], "tup": (float("inf"), 2),
            "ok": "text",
        }

    def _assert_strict_clean(self, text: str):
        """JS JSON.parse 동등 검증 — 파서가 NaN/Infinity 상수를 만나면 즉시 fail."""
        def _no_const(s):
            raise AssertionError(f"non-finite constant leaked into JSON: {s}")
        parsed = json.loads(text, parse_constant=_no_const)
        return parsed

    def test_write_json_replaces_non_finite_with_null(self, tmp_path):
        dest = tmp_path / "s.json"
        write_json(dest, self._payload())
        parsed = self._assert_strict_clean(dest.read_text(encoding="utf-8"))
        assert parsed["nan"] is None and parsed["inf"] is None
        assert parsed["nested"]["neg_inf"] is None and parsed["nested"]["keep"] == 1.5
        assert parsed["arr"] == [1.0, None, "s"] and parsed["tup"] == [None, 2]
        assert parsed["ok"] == "text"

    def test_append_jsonl_replaces_non_finite_with_null(self, tmp_path):
        dest = tmp_path / "log.jsonl"
        append_jsonl(dest, self._payload())
        line = dest.read_text(encoding="utf-8").splitlines()[0]
        parsed = self._assert_strict_clean(line)
        assert parsed["nan"] is None and parsed["arr"] == [1.0, None, "s"]

    def test_finite_payload_bytes_unchanged(self, tmp_path):
        """정규화가 유한 payload 의 산출 바이트를 바꾸지 않는다(기존 소비처 byte-identical)."""
        data = {"a": 1.5, "b": [1, "x", {"c": -0.25}], "t": (1, 2)}
        before = json.dumps(data, ensure_ascii=False, indent=2) + "\n"
        dest = tmp_path / "same.json"
        write_json(dest, data)
        assert dest.read_text(encoding="utf-8") == before


# ---------------------------------------------------------------------------
# append_jsonl / read_jsonl
# ---------------------------------------------------------------------------

class TestJsonl:
    def test_append_creates_file(self, tmp_path):
        dest = tmp_path / "log.jsonl"
        append_jsonl(dest, {"event": "A"})
        assert dest.exists()

    def test_append_multiple_records(self, tmp_path):
        dest = tmp_path / "log.jsonl"
        for i in range(5):
            append_jsonl(dest, {"i": i})
        records = read_jsonl(dest)
        assert len(records) == 5
        assert records[2]["i"] == 2

    def test_read_jsonl_missing_returns_empty(self, tmp_path):
        result = read_jsonl(tmp_path / "nope.jsonl")
        assert result == []

    def test_read_jsonl_skips_blank_lines(self, tmp_path):
        dest = tmp_path / "log.jsonl"
        dest.write_text('{"a":1}\n\n{"b":2}\n')
        records = read_jsonl(dest)
        assert len(records) == 2

    def test_read_jsonl_bad_line_raises(self, tmp_path):
        dest = tmp_path / "bad.jsonl"
        dest.write_text('{"ok":1}\nNOT JSON\n')
        with pytest.raises(json.JSONDecodeError):
            read_jsonl(dest)

    def test_unicode_in_jsonl(self, tmp_path):
        dest = tmp_path / "u.jsonl"
        append_jsonl(dest, {"sym": "삼성전자"})
        result = read_jsonl(dest)
        assert result[0]["sym"] == "삼성전자"


# ---------------------------------------------------------------------------
# read_json_state — the fail-safe shared state reader (kill switch + trading arm).
# It must NEVER raise, and must keep MISSING distinct from UNREADABLE (callers map them to
# OPPOSITE safe directions). Each case below would have crashed the narrow (JSONDecodeError,
# OSError) catch the gates used to copy independently.
# ---------------------------------------------------------------------------

class TestReadJsonState:
    def test_missing_file_is_missing_sentinel(self, tmp_path):
        assert read_json_state(tmp_path / "nope.json") is JsonStateRead.MISSING

    def test_valid_object_returned_as_dict(self, tmp_path):
        p = tmp_path / "s.json"
        write_json(p, {"active": True, "reason": "삼성"})  # unicode round-trips via utf-8
        out = read_json_state(p)
        assert out == {"active": True, "reason": "삼성"}

    def test_valid_non_object_returned_verbatim(self, tmp_path):
        # A present-but-non-object payload is NOT unreadable — it parses fine; the CALLER decides it
        # is unusable (so json.loads results like list/int are returned as-is, never a sentinel).
        p = tmp_path / "s.json"
        p.write_text("[1, 2, 3]", encoding="utf-8")
        assert read_json_state(p) == [1, 2, 3]

    def test_malformed_json_is_unreadable(self, tmp_path):
        p = tmp_path / "s.json"
        p.write_text("{ not json", encoding="utf-8")
        assert read_json_state(p) is JsonStateRead.UNREADABLE

    def test_non_utf8_bytes_is_unreadable(self, tmp_path):
        # read_text raises UnicodeDecodeError (a ValueError, NOT OSError/JSONDecodeError).
        p = tmp_path / "s.json"
        p.write_bytes(b"\xff\xfe\x00 not utf-8")
        assert read_json_state(p) is JsonStateRead.UNREADABLE

    def test_huge_int_is_unreadable(self, tmp_path):
        # json.loads raises a bare ValueError (Python 3.11 int-string digit limit).
        p = tmp_path / "s.json"
        p.write_text("1" * 4400, encoding="utf-8")
        assert read_json_state(p) is JsonStateRead.UNREADABLE

    def test_deeply_nested_is_unreadable(self, tmp_path):
        # Deep nesting overflows the JSON scanner recursion → RecursionError.
        p = tmp_path / "s.json"
        p.write_text("[" * 60000 + "]" * 60000, encoding="utf-8")
        assert read_json_state(p) is JsonStateRead.UNREADABLE

    def test_exists_oserror_is_unreadable(self, tmp_path, monkeypatch):
        # exists() is INSIDE the guard, so an OSError it raises (e.g. PermissionError) fails safe to
        # UNREADABLE rather than propagating.
        from pathlib import Path

        p = tmp_path / "s.json"
        p.write_text("{}", encoding="utf-8")

        def boom(self):
            raise PermissionError("traverse denied")

        monkeypatch.setattr(Path, "exists", boom)
        assert read_json_state(p) is JsonStateRead.UNREADABLE

    def test_missing_and_unreadable_are_distinct(self, tmp_path):
        # The whole point of the sentinel: the kill switch maps MISSING→inactive but UNREADABLE→ACTIVE
        # (opposite directions), so the two must never collapse.
        assert JsonStateRead.MISSING is not JsonStateRead.UNREADABLE

    def test_non_pathlike_input_is_unreadable_not_crash(self):
        # The never-raise contract holds even for a bad (non-pathlike) caller input — Path(None)
        # raises TypeError INSIDE the guard → UNREADABLE (a damaged-state safe direction for both
        # gates), never crashing the order-loop tick (Codex /codex-safety 2026-06-13).
        assert read_json_state(None) is JsonStateRead.UNREADABLE
        assert read_json_state(123) is JsonStateRead.UNREADABLE


def test_write_json_fsyncs_the_temp_file_before_replacing(tmp_path, monkeypatch):
    """2026-09-06 정전 실사고: fsync 없이 rename 만 하면 NTFS 가 내용을 0x00 으로 남긴다.
    temp 파일 fd 에 대한 os.fsync 가 os.replace **이전**에 호출되어야 한다."""
    import os as _os

    from stockbot.shared.utils import atomic_json as aj

    calls: list[str] = []
    real_fsync, real_replace = _os.fsync, _os.replace

    def _fsync(fd):
        calls.append("fsync")
        return real_fsync(fd)

    def _replace(src, dst):
        calls.append("replace")
        return real_replace(src, dst)

    monkeypatch.setattr(aj.os, "fsync", _fsync)
    monkeypatch.setattr(aj.os, "replace", _replace)
    aj.write_json(tmp_path / "x.json", {"a": 1})
    assert calls == ["fsync", "replace"], calls
