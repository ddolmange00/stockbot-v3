"""Tests for common/contracts/candidate_schema.py."""
import json
from pathlib import Path

import pytest

from common.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateSchemaError,
    parse_candidate_file,
)

# ---------------------------------------------------------------------------
# Load sample fixture
# ---------------------------------------------------------------------------

SAMPLE_PATH = (
    Path(__file__).parent.parent.parent
    / "shared/candidates/sample_US_PREMARKET_2026-05-29.json"
)


def _sample() -> dict:
    with SAMPLE_PATH.open() as fh:
        return json.load(fh)


# ---------------------------------------------------------------------------
# Happy path
# ---------------------------------------------------------------------------

class TestHappyPath:
    def test_parse_sample(self):
        raw = _sample()
        cf = parse_candidate_file(raw)
        assert cf.schema_version == SCHEMA_VERSION
        assert cf.market == "US"
        assert cf.scan_mode == "PREMARKET"
        assert len(cf.candidates) == 2

    def test_first_candidate_fields(self):
        cf = parse_candidate_file(_sample())
        c = cf.candidates[0]
        assert c.symbol == "NVDA"
        assert c.rank == 1
        assert 0.0 <= c.context_score <= 100.0
        assert "INTRADAY_ORB" in c.allowed_playbooks
        assert c.key_levels.prior_high == 128.4

    def test_roundtrip(self):
        raw = _sample()
        cf = parse_candidate_file(raw)
        out = cf.to_dict()
        assert out["schema_version"] == SCHEMA_VERSION
        assert len(out["candidates"]) == 2
        assert out["candidates"][0]["symbol"] == "NVDA"

    def test_data_quality_stale_list(self):
        raw = _sample()
        raw["data_quality"]["stale_symbols"] = ["TSLA"]
        cf = parse_candidate_file(raw)
        assert "TSLA" in cf.data_quality.stale_symbols

    def test_optional_key_levels_absent(self):
        raw = _sample()
        del raw["candidates"][0]["key_levels"]["vwap"]
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].key_levels.vwap is None

    def test_empty_risk_flags(self):
        cf = parse_candidate_file(_sample())
        assert cf.candidates[0].risk_flags == ()

    def test_empty_allowed_playbooks_is_ok(self):
        raw = _sample()
        raw["candidates"][0]["allowed_playbooks"] = []
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].allowed_playbooks == ()

    def test_engine_family_scores_zero_defaults(self):
        raw = _sample()
        raw["candidates"][0]["engine_family_scores"] = {}
        cf = parse_candidate_file(raw)
        efs = cf.candidates[0].engine_family_scores
        assert efs.liquidity == 0.0
        assert efs.risk == 0.0


# ---------------------------------------------------------------------------
# Forbidden fields
# ---------------------------------------------------------------------------

class TestForbiddenFields:
    @pytest.mark.parametrize("field_name", [
        "action", "buy", "sell", "order_side", "trade_eligible",
        "entry_signal", "buy_signal", "order_type",
    ])
    def test_forbidden_root(self, field_name):
        raw = _sample()
        raw[field_name] = "something"
        with pytest.raises(CandidateSchemaError, match="forbidden"):
            parse_candidate_file(raw)

    def test_forbidden_in_candidate(self):
        raw = _sample()
        raw["candidates"][0]["action"] = "BUY"
        with pytest.raises(CandidateSchemaError, match="forbidden"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# Schema version
# ---------------------------------------------------------------------------

class TestSchemaVersion:
    def test_wrong_version(self):
        raw = _sample()
        raw["schema_version"] = "candidate.v2"
        with pytest.raises(CandidateSchemaError, match="schema_version"):
            parse_candidate_file(raw)

    def test_missing_version(self):
        raw = _sample()
        del raw["schema_version"]
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# Market / scan_mode enums
# ---------------------------------------------------------------------------

class TestEnums:
    def test_invalid_market(self):
        raw = _sample()
        raw["market"] = "FOREX"
        with pytest.raises(CandidateSchemaError, match="market"):
            parse_candidate_file(raw)

    def test_invalid_scan_mode(self):
        raw = _sample()
        raw["scan_mode"] = "OVERNIGHT"
        with pytest.raises(CandidateSchemaError, match="scan_mode"):
            parse_candidate_file(raw)

    def test_invalid_candidate_type(self):
        raw = _sample()
        raw["candidates"][0]["candidate_types"] = ["MAGIC_SIGNAL"]
        with pytest.raises(CandidateSchemaError, match="candidate_types"):
            parse_candidate_file(raw)

    def test_invalid_playbook(self):
        raw = _sample()
        raw["candidates"][0]["allowed_playbooks"] = ["MYSTERY_PLAY"]
        with pytest.raises(CandidateSchemaError, match="allowed_playbooks"):
            parse_candidate_file(raw)

    def test_invalid_activation_condition(self):
        raw = _sample()
        raw["candidates"][0]["activation_required"] = ["moon_phase"]
        with pytest.raises(CandidateSchemaError, match="activation_required"):
            parse_candidate_file(raw)

    def test_invalid_risk_flag(self):
        raw = _sample()
        raw["candidates"][0]["risk_flags"] = ["unknown_flag"]
        with pytest.raises(CandidateSchemaError, match="risk_flags"):
            parse_candidate_file(raw)

    def test_invalid_data_quality_status(self):
        raw = _sample()
        raw["data_quality"]["status"] = "UNKNOWN"
        with pytest.raises(CandidateSchemaError, match="status"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# Score bounds
# ---------------------------------------------------------------------------

class TestScoreBounds:
    def test_context_score_above_100(self):
        raw = _sample()
        raw["candidates"][0]["context_score"] = 101
        with pytest.raises(CandidateSchemaError, match="context_score"):
            parse_candidate_file(raw)

    def test_context_score_negative(self):
        raw = _sample()
        raw["candidates"][0]["context_score"] = -1
        with pytest.raises(CandidateSchemaError, match="context_score"):
            parse_candidate_file(raw)

    def test_family_score_above_100(self):
        raw = _sample()
        raw["candidates"][0]["engine_family_scores"]["liquidity"] = 105
        with pytest.raises(CandidateSchemaError, match="liquidity"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# Key level validation
# ---------------------------------------------------------------------------

class TestKeyLevels:
    def test_negative_price_rejected(self):
        raw = _sample()
        raw["candidates"][0]["key_levels"]["prior_high"] = -10.0
        with pytest.raises(CandidateSchemaError, match="prior_high"):
            parse_candidate_file(raw)

    def test_zero_price_rejected(self):
        raw = _sample()
        raw["candidates"][0]["key_levels"]["support"] = 0
        with pytest.raises(CandidateSchemaError, match="support"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# Structural errors
# ---------------------------------------------------------------------------

class TestStructuralErrors:
    def test_candidates_not_list(self):
        raw = _sample()
        raw["candidates"] = {}
        with pytest.raises(CandidateSchemaError, match="candidates"):
            parse_candidate_file(raw)

    def test_root_not_dict(self):
        with pytest.raises(CandidateSchemaError, match="root"):
            parse_candidate_file(["not", "a", "dict"])

    def test_rank_zero_rejected(self):
        raw = _sample()
        raw["candidates"][0]["rank"] = 0
        with pytest.raises(CandidateSchemaError, match="rank"):
            parse_candidate_file(raw)

    def test_empty_candidate_types(self):
        raw = _sample()
        raw["candidates"][0]["candidate_types"] = []
        with pytest.raises(CandidateSchemaError, match="candidate_types"):
            parse_candidate_file(raw)

    def test_missing_trading_date(self):
        raw = _sample()
        del raw["trading_date"]
        with pytest.raises(CandidateSchemaError, match="trading_date"):
            parse_candidate_file(raw)

    def test_bad_trading_date_format(self):
        raw = _sample()
        raw["trading_date"] = "29/05/2026"
        with pytest.raises(CandidateSchemaError, match="trading_date"):
            parse_candidate_file(raw)

    def test_bad_created_at(self):
        raw = _sample()
        raw["created_at_utc"] = "not-a-date"
        with pytest.raises(CandidateSchemaError, match="created_at_utc"):
            parse_candidate_file(raw)
