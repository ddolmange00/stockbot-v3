"""Tests for v3_trader/candidate_loader/validator.py."""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

from v3_trader.candidate_loader.validator import validate

_SAMPLE = Path("shared/candidates/sample_US_PREMARKET_2026-05-29.json")
# Fixed reference clock so expiry checks are deterministic regardless of when
# the suite runs (the sample carries a same-day expires_at timestamp).
_NOW = datetime(2026, 5, 29, 6, 0, tzinfo=UTC)


def _raw() -> dict:
    return json.loads(_SAMPLE.read_text())


class TestValidate:
    def test_valid_sample_passes(self):
        vr = validate(_raw(), today="2026-05-29", now=_NOW)
        assert vr.ok
        assert vr.candidate_file is not None
        assert vr.reason == ""

    def test_wrong_date_rejected(self):
        vr = validate(_raw(), today="2026-05-30", now=_NOW)
        assert not vr.ok
        assert "stale_date" in vr.reason

    def test_expired_rejected(self):
        raw = _raw()
        raw["expires_at"] = "2020-01-01T00:00:00+00:00"
        vr = validate(raw, today="2026-05-29", now=_NOW)
        assert not vr.ok
        assert "expired" in vr.reason

    def test_schema_error_rejected(self):
        raw = _raw()
        raw["schema_version"] = "bad.version"
        vr = validate(raw, today="2026-05-29", now=_NOW)
        assert not vr.ok
        assert "schema_error" in vr.reason

    def test_forbidden_field_rejected(self):
        raw = _raw()
        raw["action"] = "BUY"
        vr = validate(raw, today="2026-05-29", now=_NOW)
        assert not vr.ok
        assert "schema_error" in vr.reason

    def test_stale_data_quality_rejected(self):
        raw = _raw()
        raw["data_quality"]["status"] = "STALE"
        vr = validate(raw, today="2026-05-29", now=_NOW)
        assert not vr.ok
        assert "data_quality" in vr.reason

    def test_corrupt_data_quality_rejected(self):
        raw = _raw()
        raw["data_quality"]["status"] = "CORRUPT"
        vr = validate(raw, today="2026-05-29", now=_NOW)
        assert not vr.ok
        assert "data_quality" in vr.reason

    def test_warn_data_quality_accepted(self):
        raw = _raw()
        raw["data_quality"]["status"] = "WARN"
        vr = validate(raw, today="2026-05-29", now=_NOW)
        assert vr.ok

    def test_candidate_file_contents(self):
        vr = validate(_raw(), today="2026-05-29", now=_NOW)
        cf = vr.candidate_file
        assert cf.market == "US"
        assert cf.scan_mode == "PREMARKET"
        assert len(cf.candidates) == 2
        assert cf.candidates[0].symbol == "NVDA"

    def test_empty_dict_rejected(self):
        vr = validate({}, today="2026-05-29", now=_NOW)
        assert not vr.ok
        assert "schema_error" in vr.reason
