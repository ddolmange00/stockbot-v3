"""Tests for engine/shared/utils/atomic_json.py."""
import json
import threading

import pytest
from trade.shared.utils.atomic_json import (
    AtomicWriteError,
    JsonStateRead,
    append_jsonl,
    read_json,
    read_json_or_none,
    read_json_state,
    read_jsonl,
    write_json,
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
        content = dest.read_text()
        assert "\n" in content  # pretty-printed

    @pytest.mark.parametrize("bad", [float("nan"), float("inf"), float("-inf")])
    def test_nonfinite_float_rejected_as_atomic_write_error(self, tmp_path, bad):
        # allow_nan=False: a non-finite float must fail the write LOUDLY as
        # AtomicWriteError (⊂ OSError — every caller's existing degradation path),
        # never serialize a non-standard NaN/Infinity token that breaks the
        # dashboard's browser JSON.parse.
        dest = tmp_path / "out.json"
        write_json(dest, {"ok": 1.0})
        with pytest.raises(AtomicWriteError):
            write_json(dest, {"v": bad})
        # The previous good file is untouched and no tmp litter remains.
        assert read_json(dest) == {"ok": 1.0}
        assert list(tmp_path.glob("*.tmp")) == []

    def test_nonfinite_nested_rejected(self, tmp_path):
        dest = tmp_path / "nested.json"
        with pytest.raises(AtomicWriteError):
            write_json(dest, {"a": {"b": [1.0, float("nan")]}})
        assert not dest.exists()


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
