"""Tests for common/contracts/candidate_schema.py."""
import pytest

from common.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    CandidateSchemaError,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
    parse_candidate_file,
)

# ---------------------------------------------------------------------------
# In-memory sample fixture
# ---------------------------------------------------------------------------
# A schema-valid candidate.v1 document built from the contract dataclasses.
# Unit tests for the contract must not depend on a file under shared/.


def _sample() -> dict:
    item0 = CandidateItem(
        symbol="NVDA",
        rank=1,
        context_score=82.5,
        intraday_potential_score=78.0,
        swing_context_score=64.0,
        candidate_types=("INTRADAY_ORB",),
        engine_family_scores=EngineFamilyScores(
            liquidity=90.0,
            volume=75.0,
            trend=70.0,
            level=80.0,
            event=10.0,
            regime=60.0,
            risk=20.0,
            playbook=85.0,
        ),
        allowed_playbooks=("INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM"),
        key_levels=KeyLevels(
            prior_high=128.4,
            prior_low=120.1,
            support=122.0,
            resistance=130.0,
            vwap=125.3,
        ),
        activation_required=("rvol_confirm", "vwap_control"),
        risk_flags=(),
        engine_votes=(),
    )
    item1 = CandidateItem(
        symbol="TSLA",
        rank=2,
        context_score=71.0,
        intraday_potential_score=68.0,
        swing_context_score=55.0,
        candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(
            liquidity=85.0,
            volume=60.0,
            trend=72.0,
            level=66.0,
            event=5.0,
            regime=58.0,
            risk=25.0,
            playbook=70.0,
        ),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(
            prior_high=255.0,
            prior_low=240.0,
            support=242.0,
            resistance=258.0,
            vwap=250.5,
        ),
        activation_required=("level_respect",),
        risk_flags=(),
        engine_votes=(),
    )
    doc = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date="2026-05-29",
        market="US",
        scan_mode="PREMARKET",
        created_at_utc="2026-05-29T13:00:00+00:00",
        expires_at="2026-05-29T21:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
        candidates=(item0, item1),
    )
    return doc.to_dict()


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
