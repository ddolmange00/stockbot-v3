"""Tests for engine/shared/utils/provenance.py and the candidate Provenance contract."""
from __future__ import annotations

from stockbot.shared.contracts.candidate_schema import Provenance, parse_candidate_file
from stockbot.shared.utils.provenance import current_git_sha, hostname, new_run_id


class TestPrimitives:
    def test_run_id_is_short_and_unique(self):
        a = new_run_id()
        b = new_run_id()
        assert len(a) == 12
        assert a != b

    def test_git_sha_is_str_or_none(self):
        sha = current_git_sha()
        assert sha is None or isinstance(sha, str)

    def test_git_sha_cached(self):
        # second call must return the same cached value (no re-shelling out)
        assert current_git_sha() == current_git_sha()

    def test_hostname_nonempty(self):
        assert isinstance(hostname(), str)
        assert hostname() != ""


class TestProvenanceContract:
    def test_to_dict_drops_none_optionals(self):
        prov = Provenance(run_id="r1", generator="g", git_sha=None, host=None)
        d = prov.to_dict()
        assert d == {"run_id": "r1", "generator": "g"}
        assert "git_sha" not in d
        assert "host" not in d

    def test_to_dict_keeps_present_optionals(self):
        prov = Provenance(run_id="r1", generator="g", git_sha="abc123", host="h")
        d = prov.to_dict()
        assert d == {"run_id": "r1", "generator": "g", "git_sha": "abc123", "host": "h"}

    def test_to_dict_keeps_market_regime(self):
        # RG-M1: scan-time regime label is a file-level cohort axis carried in provenance.
        prov = Provenance(run_id="r1", generator="g", market_regime="STRONG")
        assert prov.to_dict()["market_regime"] == "STRONG"

    def test_to_dict_drops_none_market_regime(self):
        prov = Provenance(run_id="r1", generator="g")
        assert "market_regime" not in prov.to_dict()


def _valid_raw(provenance: dict | None) -> dict:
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
    if provenance is not None:
        raw["provenance"] = provenance
    return raw


class TestParseProvenance:
    def test_absent_provenance_is_none(self):
        cf = parse_candidate_file(_valid_raw(None))
        assert cf.provenance is None

    def test_valid_provenance_parsed(self):
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "stockbot.app.scan.scan_runner",
                        "git_sha": "abc", "host": "h"})
        )
        assert cf.provenance is not None
        assert cf.provenance.run_id == "r1"
        assert cf.provenance.git_sha == "abc"

    def test_malformed_provenance_dropped_not_rejected(self):
        # missing required run_id/generator → drop the block, keep the file valid
        cf = parse_candidate_file(_valid_raw({"git_sha": "abc"}))
        assert cf.provenance is None

    def test_non_dict_provenance_dropped(self):
        cf = parse_candidate_file(_valid_raw("not-a-dict"))  # type: ignore[arg-type]
        assert cf.provenance is None

    def test_market_regime_parsed(self):
        # RG-M1: scan-time regime survives round-trip as a file-level cohort axis (Track2 stratify).
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "stockbot.app.scan.scan_runner",
                        "market_regime": "STRONG"})
        )
        assert cf.provenance is not None
        assert cf.provenance.market_regime == "STRONG"

    def test_market_regime_absent_is_none(self):
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "stockbot.app.scan.scan_runner"})
        )
        assert cf.provenance is not None and cf.provenance.market_regime is None

    def test_market_regime_non_str_is_none(self):
        # lenient: a malformed regime value drops to None, never raises (observability metadata).
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "stockbot.app.scan.scan_runner",
                        "market_regime": 123})
        )
        assert cf.provenance is not None and cf.provenance.market_regime is None

    def test_round_trip_through_to_dict(self):
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "g", "git_sha": "abc", "host": "h"})
        )
        again = parse_candidate_file(cf.to_dict())
        assert again.provenance == cf.provenance

    def test_market_context_parsed(self):
        # flow/03: scan-level MarketContext superset survives round-trip as a provenance dict.
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "g",
                        "market_context": {"asof_session": "2026-06-20",
                                           "kospi": {"microstructure": "normal"}}})
        )
        assert cf.provenance is not None
        assert cf.provenance.market_context is not None
        assert cf.provenance.market_context["asof_session"] == "2026-06-20"

    def test_market_context_non_dict_is_none(self):
        # lenient: a malformed market_context drops to None, never raises.
        cf = parse_candidate_file(
            _valid_raw({"run_id": "r1", "generator": "g", "market_context": "not-a-dict"})
        )
        assert cf.provenance is not None and cf.provenance.market_context is None

    def test_market_context_absent_byte_identity(self):
        # ★ market_context 미설정 → to_dict() 에 키 부재 (RG-M1 market_regime 무관·byte-identity 보존).
        cf = parse_candidate_file(_valid_raw({"run_id": "r1", "generator": "g"}))
        assert cf.provenance is not None
        assert cf.provenance.market_context is None
        assert "market_context" not in cf.provenance.to_dict()
