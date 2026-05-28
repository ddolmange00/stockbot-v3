"""Tests for common/utils/atomic_json.py."""
import json
import threading

import pytest

from common.utils.atomic_json import (
    append_jsonl,
    read_json,
    read_json_or_none,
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
