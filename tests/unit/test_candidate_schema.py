"""Tests for common/contracts/candidate_schema.py."""
import copy

import pytest

from common.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateSchemaError,
    parse_candidate_file,
)

# ---------------------------------------------------------------------------
# Inline sample fixture
#
# Self-contained: tests must NOT read from shared/candidates/ (that path is the
# v3_discord -> v3_trader runtime boundary, not a test fixture store). Each test
# mutates the dict it gets back, so _sample() returns a fresh deep copy.
# ---------------------------------------------------------------------------

_SAMPLE_TEMPLATE: dict = {
    "schema_version": SCHEMA_VERSION,
    "trading_date": "2026-05-29",
    "market": "US",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-05-29T08:30:00+00:00",
    "expires_at": "2026-05-29T20:00:00+00:00",
    "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
    "candidates": [
        {
            "symbol": "NVDA",
            "rank": 1,
            "context_score": 82.5,
            "intraday_potential_score": 78.0,
            "swing_context_score": 60.0,
            "candidate_types": ["INTRADAY_ORB"],
            "engine_family_scores": {
                "liquidity": 90.0, "volume": 85.0, "trend": 70.0, "level": 75.0,
                "event": 40.0, "regime": 65.0, "risk": 20.0, "playbook": 80.0,
            },
            "allowed_playbooks": ["INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM"],
            "key_levels": {
                "prior_high": 128.4, "prior_low": 119.1, "support": 121.0,
                "resistance": 130.0, "vwap": 124.5, "orb_high": 126.0, "orb_low": 123.0,
            },
            "activation_required": ["spread_ok", "rvol_confirm"],
            "risk_flags": [],
            "engine_votes": [],
        },
        {
            "symbol": "AMD",
            "rank": 2,
            "context_score": 71.0,
            "intraday_potential_score": 66.0,
            "swing_context_score": 55.0,
            "candidate_types": ["INTRADAY_MOMENTUM"],
            "engine_family_scores": {
                "liquidity": 80.0, "volume": 78.0, "trend": 60.0, "level": 62.0,
                "event": 30.0, "regime": 65.0, "risk": 25.0, "playbook": 70.0,
            },
            "allowed_playbooks": ["INTRADAY_MOMENTUM_CHASE"],
            "key_levels": {"prior_high": 168.0, "vwap": 162.0},
            "activation_required": ["rvol_confirm"],
            "risk_flags": [],
            "engine_votes": [],
        },
    ],
}


def _sample() -> dict:
    return copy.deepcopy(_SAMPLE_TEMPLATE)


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

    def test_nan_price_rejected(self):
        # float("nan") <= 0 is False, so NaN would survive a bare positivity
        # check and round-trip through json (Python json allows NaN by default).
        raw = _sample()
        raw["candidates"][0]["key_levels"]["support"] = float("nan")
        with pytest.raises(CandidateSchemaError, match="support"):
            parse_candidate_file(raw)

    def test_positive_inf_price_rejected(self):
        # float("inf") <= 0 is False — must be caught by the finiteness check.
        raw = _sample()
        raw["candidates"][0]["key_levels"]["support"] = float("inf")
        with pytest.raises(CandidateSchemaError, match="support"):
            parse_candidate_file(raw)

    def test_negative_inf_price_rejected(self):
        raw = _sample()
        raw["candidates"][0]["key_levels"]["resistance"] = float("-inf")
        with pytest.raises(CandidateSchemaError, match="resistance"):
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


# ---------------------------------------------------------------------------
# SCAN-2: optional scan_profile (canonical in-file ScanProfile identity)
# ---------------------------------------------------------------------------

class TestScanProfile:
    def test_absent_scan_profile_is_none_backward_compat(self):
        # Pre-SCAN-2 files (and on-demand /scan) omit scan_profile → parses as None,
        # and to_dict does NOT emit the key (no null pollution).
        raw = _sample()
        assert "scan_profile" not in raw
        cf = parse_candidate_file(raw)
        assert cf.scan_profile is None
        assert "scan_profile" not in cf.to_dict()

    def test_scan_profile_roundtrip(self):
        raw = _sample()
        raw["scan_profile"] = "nxt_after"
        cf = parse_candidate_file(raw)
        assert cf.scan_profile == "nxt_after"
        out = cf.to_dict()
        assert out["scan_profile"] == "nxt_after"
        # Round-trips identically: distinguishes NXT_AFTER from CLOSE_REVIEW even though
        # both fold to scan_mode CLOSE.
        assert parse_candidate_file(out).scan_profile == "nxt_after"

    def test_non_string_scan_profile_rejected(self):
        raw = _sample()
        raw["scan_profile"] = 123
        with pytest.raises(CandidateSchemaError, match="scan_profile"):
            parse_candidate_file(raw)

    def test_scan_profile_not_a_forbidden_field(self):
        # scan_profile is provenance/identity, not a trade instruction — must pass the
        # forbidden-field guard.
        raw = _sample()
        raw["scan_profile"] = "premarket_daily"
        cf = parse_candidate_file(raw)  # no raise
        assert cf.scan_profile == "premarket_daily"


# ---------------------------------------------------------------------------
# playbook_levels (audit 2026-06-10 M1: playbook-paired thesis levels)
# ---------------------------------------------------------------------------

class TestPlaybookLevels:
    def test_absent_parses_to_empty(self):
        cf = parse_candidate_file(_sample())  # older files have no playbook_levels
        assert cf.candidates[0].playbook_levels == {}

    def test_roundtrip_paired_levels(self):
        raw = _sample()
        raw["candidates"][0]["playbook_levels"] = {
            "INTRADAY_ORB": {"orb_high": 126.0, "support": 121.0},
        }
        cf = parse_candidate_file(raw)
        paired = cf.candidates[0].playbook_levels["INTRADAY_ORB"]
        assert paired.orb_high == 126.0 and paired.support == 121.0
        out = cf.to_dict()
        assert out["candidates"][0]["playbook_levels"] == {
            "INTRADAY_ORB": {"orb_high": 126.0, "support": 121.0},
        }
        # 재파싱도 동일(계약 안정)
        assert parse_candidate_file(out).candidates[0].playbook_levels[
            "INTRADAY_ORB"
        ].orb_high == 126.0

    def test_empty_omitted_from_serialization(self):
        cf = parse_candidate_file(_sample())
        assert "playbook_levels" not in cf.to_dict()["candidates"][0]

    def test_unknown_playbook_key_rejected(self):
        raw = _sample()
        raw["candidates"][0]["playbook_levels"] = {"NOT_A_PLAYBOOK": {"support": 1.0}}
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_playbook_not_in_allowed_rejected(self):
        raw = _sample()
        # SWING_BREAKOUT은 화이트리스트엔 있으나 이 후보의 allowed_playbooks엔 없음
        raw["candidates"][0]["playbook_levels"] = {"SWING_BREAKOUT": {"resistance": 130.0}}
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_invalid_level_value_rejected(self):
        raw = _sample()
        raw["candidates"][0]["playbook_levels"] = {"INTRADAY_ORB": {"support": -5.0}}
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# market_cap_krw (audit 2026-06-10 M4: tier fact for trader-side classification)
# ---------------------------------------------------------------------------

class TestMarketCapKrw:
    def test_absent_parses_to_none(self):
        cf = parse_candidate_file(_sample())  # older files have no market_cap_krw
        assert cf.candidates[0].market_cap_krw is None

    def test_roundtrip(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_krw"] = 250_000_000_000.0
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].market_cap_krw == 250_000_000_000.0
        out = cf.to_dict()
        assert out["candidates"][0]["market_cap_krw"] == 250_000_000_000.0
        assert parse_candidate_file(out).candidates[0].market_cap_krw == 250_000_000_000.0

    def test_none_omitted_from_serialization(self):
        cf = parse_candidate_file(_sample())
        assert "market_cap_krw" not in cf.to_dict()["candidates"][0]

    def test_non_number_rejected(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_krw"] = "big"
        with pytest.raises(CandidateSchemaError, match="market_cap_krw"):
            parse_candidate_file(raw)

    def test_bool_rejected(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_krw"] = True
        with pytest.raises(CandidateSchemaError, match="market_cap_krw"):
            parse_candidate_file(raw)

    def test_nonpositive_rejected(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_krw"] = 0
        with pytest.raises(CandidateSchemaError, match="market_cap_krw"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# capture_price / capture_volume (DASH-2b: scan-time price/volume, observability)
# ---------------------------------------------------------------------------

class TestCaptureFields:
    def test_absent_parses_to_none(self):
        cf = parse_candidate_file(_sample())  # older files have no capture fields
        assert cf.candidates[0].capture_price is None
        assert cf.candidates[0].capture_volume is None

    def test_roundtrip(self):
        raw = _sample()
        raw["candidates"][0]["capture_price"] = 55700.0
        raw["candidates"][0]["capture_volume"] = 1234567
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].capture_price == 55700.0
        assert cf.candidates[0].capture_volume == 1234567
        out = cf.to_dict()
        assert out["candidates"][0]["capture_price"] == 55700.0
        assert out["candidates"][0]["capture_volume"] == 1234567
        reparsed = parse_candidate_file(out).candidates[0]
        assert reparsed.capture_price == 55700.0 and reparsed.capture_volume == 1234567

    def test_none_omitted_from_serialization(self):
        out = parse_candidate_file(_sample()).to_dict()["candidates"][0]
        assert "capture_price" not in out and "capture_volume" not in out

    def test_zero_volume_allowed(self):
        raw = _sample()
        raw["candidates"][0]["capture_volume"] = 0  # a halted/illiquid name can have 0 volume
        assert parse_candidate_file(raw).candidates[0].capture_volume == 0

    def test_nonpositive_price_rejected(self):
        raw = _sample()
        raw["candidates"][0]["capture_price"] = 0
        with pytest.raises(CandidateSchemaError, match="capture_price"):
            parse_candidate_file(raw)

    def test_non_integer_volume_rejected(self):
        raw = _sample()
        raw["candidates"][0]["capture_volume"] = 1234.5
        with pytest.raises(CandidateSchemaError, match="capture_volume"):
            parse_candidate_file(raw)


class TestIdentityKeyCanonicalization:
    def test_padded_symbol_rejected(self):
        # symbol은 identity 키(보유/중복/만료 비교 전부 문자열 동등) — ' NVDA' silent 불일치 차단
        raw = _sample()
        raw["candidates"][0]["symbol"] = " NVDA"
        with pytest.raises(CandidateSchemaError, match="whitespace"):
            parse_candidate_file(raw)

    def test_non_zero_padded_date_rejected(self):
        # strptime은 '2026-5-9'도 수용 — 파일명/코호트 키라 canonical 강제(round-trip)
        raw = _sample()
        raw["trading_date"] = "2026-5-9"
        with pytest.raises(CandidateSchemaError, match="zero-padded"):
            parse_candidate_file(raw)
