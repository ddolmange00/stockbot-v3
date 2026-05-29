"""Tests for v3_trader/candidate_loader/loader.py."""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

from v3_trader.candidate_loader.loader import load_candidates

_SAMPLE = Path("shared/candidates/sample_US_PREMARKET_2026-05-29.json")
# Fixed reference clock so expiry checks are deterministic regardless of when
# the suite runs (the candidate files carry same-day expires_at timestamps).
_NOW = datetime(2026, 5, 29, 6, 0, tzinfo=UTC)


def _make_candidate_file(tmp_path: Path, name: str, overrides: dict | None = None) -> Path:
    raw = json.loads(_SAMPLE.read_text())
    if overrides:
        raw.update(overrides)
    path = tmp_path / name
    path.write_text(json.dumps(raw))
    return path


class TestLoadCandidates:
    def test_loads_valid_file(self, tmp_path):
        _make_candidate_file(tmp_path, "US_PREMARKET_2026-05-29.json")
        results = load_candidates(tmp_path, today="2026-05-29", now=_NOW)
        assert len(results) == 1
        assert results[0].market == "US"

    def test_empty_dir_returns_empty(self, tmp_path):
        results = load_candidates(tmp_path, today="2026-05-29", now=_NOW)
        assert results == []

    def test_nonexistent_dir_returns_empty(self, tmp_path):
        results = load_candidates(tmp_path / "nonexistent", today="2026-05-29", now=_NOW)
        assert results == []

    def test_skips_non_candidate_filenames(self, tmp_path):
        (tmp_path / "README.txt").write_text("not a candidate")
        (tmp_path / "random.json").write_text("{}")
        results = load_candidates(tmp_path, today="2026-05-29", now=_NOW)
        assert results == []

    def test_rejects_wrong_date_file(self, tmp_path):
        _make_candidate_file(tmp_path, "KR_INTRADAY_2026-05-29.json")
        results = load_candidates(tmp_path, today="2026-05-30", now=_NOW)
        assert results == []

    def test_rejects_corrupt_json(self, tmp_path):
        p = tmp_path / "US_PREMARKET_2026-05-29.json"
        p.write_text("not json {{{")
        results = load_candidates(tmp_path, today="2026-05-29", now=_NOW)
        assert results == []

    def test_rejects_stale_data_quality(self, tmp_path):
        _make_candidate_file(
            tmp_path,
            "US_PREMARKET_2026-05-29.json",
            overrides={"data_quality": {"status": "STALE", "provider": "test", "stale_symbols": []}},
        )
        results = load_candidates(tmp_path, today="2026-05-29", now=_NOW)
        assert results == []

    def test_loads_multiple_valid_files(self, tmp_path):
        _make_candidate_file(tmp_path, "US_PREMARKET_2026-05-29.json")
        raw_kr = json.loads(_SAMPLE.read_text())
        raw_kr["market"] = "KR"
        raw_kr["scan_mode"] = "INTRADAY"
        (tmp_path / "KR_INTRADAY_2026-05-29.json").write_text(json.dumps(raw_kr))

        results = load_candidates(tmp_path, today="2026-05-29", now=_NOW)
        assert len(results) == 2
        markets = {cf.market for cf in results}
        assert markets == {"US", "KR"}

    def test_import_log_written(self, tmp_path):
        log_path = tmp_path / "logs" / "import_log.jsonl"
        _make_candidate_file(tmp_path, "US_PREMARKET_2026-05-29.json")
        load_candidates(tmp_path, today="2026-05-29", log_path=log_path, now=_NOW)
        assert log_path.exists()
        lines = log_path.read_text().splitlines()
        assert len(lines) == 1
        record = json.loads(lines[0])
        assert record["ok"] is True
        assert record["market"] == "US"
        assert record["candidates"] == 2

    def test_import_log_records_rejection(self, tmp_path):
        log_path = tmp_path / "logs" / "import_log.jsonl"
        _make_candidate_file(tmp_path, "US_PREMARKET_2026-05-29.json")
        load_candidates(tmp_path, today="2026-05-30", log_path=log_path, now=_NOW)
        assert log_path.exists()
        record = json.loads(log_path.read_text().strip())
        assert record["ok"] is False

    def test_run_id_traced_end_to_end(self, tmp_path):
        # A file produced by candidate_writer carries a run_id that the loader
        # surfaces in its import log — producer→file→consumer trace chain.
        from common.contracts.candidate_schema import DataQuality
        from v3_discord.scanner.candidate_writer import write_candidate_file

        out = tmp_path / "candidates"
        dq = DataQuality(status="OK", provider="test", stale_symbols=())
        dest = write_candidate_file([], "2026-05-29", "KR", "INTRADAY", dq, out, run_id="trace999")

        log_path = tmp_path / "logs" / "import_log.jsonl"
        load_candidates(out, today="2026-05-29", log_path=log_path, now=_NOW)

        record = json.loads(log_path.read_text().strip())
        assert record["ok"] is True
        assert record["run_id"] == "trace999"
        assert dest.exists()
