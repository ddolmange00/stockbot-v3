"""Tests for common/utils/provenance.py and provenance in candidate.v1."""
from __future__ import annotations

from common.contracts.candidate_schema import (
    DataQuality,
    Provenance,
    parse_candidate_file,
)
from common.utils import provenance


class TestPrimitives:
    def test_new_run_id_is_unique(self):
        ids = {provenance.new_run_id() for _ in range(100)}
        assert len(ids) == 100

    def test_new_run_id_format(self):
        rid = provenance.new_run_id()
        assert isinstance(rid, str)
        assert len(rid) == 12

    def test_current_git_sha_cached(self):
        # Two calls return the same object/value (cached).
        first = provenance.current_git_sha()
        second = provenance.current_git_sha()
        assert first == second

    def test_hostname_nonempty(self):
        assert provenance.hostname()


def _minimal_raw(with_provenance: bool = True) -> dict:
    raw = {
        "schema_version": "candidate.v1",
        "trading_date": "2026-05-29",
        "market": "KR",
        "scan_mode": "INTRADAY",
        "created_at_utc": "2026-05-29T00:00:00+00:00",
        "expires_at": "2026-05-29T07:00:00+00:00",
        "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
        "candidates": [],
    }
    if with_provenance:
        raw["provenance"] = {
            "run_id": "abc123def456",
            "generator": "v3_discord.scanner",
            "git_sha": "deadbeef",
            "host": "test-host",
        }
    return raw


class TestProvenanceInSchema:
    def test_parses_provenance(self):
        cf = parse_candidate_file(_minimal_raw(with_provenance=True))
        assert cf.provenance is not None
        assert cf.provenance.run_id == "abc123def456"
        assert cf.provenance.generator == "v3_discord.scanner"
        assert cf.provenance.git_sha == "deadbeef"

    def test_absent_provenance_is_none(self):
        cf = parse_candidate_file(_minimal_raw(with_provenance=False))
        assert cf.provenance is None

    def test_malformed_provenance_dropped_not_rejected(self):
        raw = _minimal_raw(with_provenance=False)
        raw["provenance"] = {"generator": "x"}  # missing run_id
        cf = parse_candidate_file(raw)  # must not raise
        assert cf.provenance is None

    def test_provenance_roundtrip(self):
        cf = parse_candidate_file(_minimal_raw(with_provenance=True))
        doc = cf.to_dict()
        assert doc["provenance"]["run_id"] == "abc123def456"
        cf2 = parse_candidate_file(doc)
        assert cf2.provenance == cf.provenance

    def test_to_dict_omits_none_provenance(self):
        from common.contracts.candidate_schema import CandidateFile

        cf = CandidateFile(
            schema_version="candidate.v1",
            trading_date="2026-05-29",
            market="KR",
            scan_mode="INTRADAY",
            created_at_utc="2026-05-29T00:00:00+00:00",
            expires_at="2026-05-29T07:00:00+00:00",
            data_quality=DataQuality(status="OK", provider="test"),
            candidates=(),
        )
        assert "provenance" not in cf.to_dict()

    def test_provenance_to_dict_omits_none_fields(self):
        p = Provenance(run_id="r1", generator="g1")
        d = p.to_dict()
        assert d == {"run_id": "r1", "generator": "g1"}
