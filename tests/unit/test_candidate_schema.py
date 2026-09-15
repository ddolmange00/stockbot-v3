"""Tests for engine/shared/contracts/candidate_schema.py."""
import copy

import pytest

from stockbot.shared.contracts.candidate_schema import (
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
            "candidate_types": ["SWING_BREAKOUT"],
            "engine_family_scores": {
                "liquidity": 90.0, "volume": 85.0, "trend": 70.0, "level": 75.0,
                "event": 40.0, "regime": 65.0, "risk": 20.0, "playbook": 80.0,
            },
            "allowed_playbooks": ["SWING_BREAKOUT", "SWING_PULLBACK_BUY"],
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
            "candidate_types": ["SWING_BREAKOUT"],
            "engine_family_scores": {
                "liquidity": 80.0, "volume": 78.0, "trend": 60.0, "level": 62.0,
                "event": 30.0, "regime": 65.0, "risk": 25.0, "playbook": 70.0,
            },
            "allowed_playbooks": ["SWING_BREAKOUT"],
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
# S3 지지 confluence ZONE (support_zone_lo/hi/count) — additive·back-compat·self-DoS 회귀
# ---------------------------------------------------------------------------

class TestSupportZone:
    """지지선 '구간' 필드: additive-optional·zone-부재 byte-동일·_opt_zone 검증·self-DoS 핀."""

    def _with_zone(self, lo, hi, count) -> dict:
        raw = _sample()
        kl = raw["candidates"][0]["key_levels"]
        kl["support_zone_lo"] = lo
        kl["support_zone_hi"] = hi
        kl["support_zone_count"] = count
        return raw

    def test_zone_absent_is_none_and_byte_identical(self):
        # 구파일(zone 키 없음) → 3 필드 None·to_dict에 zone 키 미출현(byte-동일).
        cf = parse_candidate_file(_sample())
        kl = cf.candidates[0].key_levels
        assert kl.support_zone_lo is None
        assert kl.support_zone_hi is None
        assert kl.support_zone_count is None
        out = cf.to_dict()["candidates"][0]["key_levels"]
        assert "support_zone_lo" not in out
        assert "support_zone_hi" not in out
        assert "support_zone_count" not in out

    def test_zone_roundtrip(self):
        cf = parse_candidate_file(self._with_zone(118.0, 121.5, 3))
        kl = cf.candidates[0].key_levels
        assert (kl.support_zone_lo, kl.support_zone_hi, kl.support_zone_count) == (118.0, 121.5, 3)
        kl2 = parse_candidate_file(cf.to_dict()).candidates[0].key_levels
        assert (kl2.support_zone_lo, kl2.support_zone_hi, kl2.support_zone_count) == (118.0, 121.5, 3)

    def test_degenerate_lo_equals_hi_is_legal(self):
        # 단일 지지선 = lo==hi인 degenerate zone(합법 — '선'은 폭 0 zone).
        cf = parse_candidate_file(self._with_zone(120.0, 120.0, 2))
        kl = cf.candidates[0].key_levels
        assert kl.support_zone_lo == 120.0 and kl.support_zone_hi == 120.0

    def test_zone_outside_scalar_support_parses_no_self_dos(self):
        # CRITICAL 회귀 핀: zone이 scalar .support 밖이어도 PARSE 성공. zone은 .support(min-merge)
        # 보다 넓은 좌표 집합을 클러스터링하므로 .support(121)가 nearest zone(150~151) 밖인 건 정상.
        # 드롭된 lo<=support<=hi 가드(또는 ±30% 가드)가 되살아나면 이 테스트가 실패=자가-DoS 재발 차단.
        cf = parse_candidate_file(self._with_zone(150.0, 151.0, 2))  # .support=121 (샘플), 격차 >20%
        kl = cf.candidates[0].key_levels
        assert kl.support == 121.0 and kl.support_zone_lo == 150.0  # 둘 다 보존·reject 안 함

    def test_lo_greater_than_hi_rejected(self):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_zone(122.0, 120.0, 2))

    def test_half_zone_rejected(self):
        # all-or-nothing: lo만 있고 hi/count 없음 → 손상 raise.
        raw = _sample()
        raw["candidates"][0]["key_levels"]["support_zone_lo"] = 120.0
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_count_below_two_rejected(self):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_zone(118.0, 121.0, 1))

    def test_count_non_int_rejected(self):
        # count는 int>=2 — float 2.0·bool 거부(confluence 카운트는 정수).
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_zone(118.0, 121.0, 2.0))
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_zone(118.0, 121.0, True))

    def test_zone_lo_non_positive_rejected(self):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_zone(0.0, 121.0, 2))


# ---------------------------------------------------------------------------
# A-2-6 돌파 저항 confluence ZONE (resistance_zone_lo/hi/count) — _opt_zone("resistance_zone")
# prefix 배선 확인. 검증 규칙 자체는 공유 _opt_zone(TestSupportZone가 전수)라 여기선
# prefix가 실제로 살아있는지(round-trip·byte-동일·대표 reject 1개)만 핀.
# ---------------------------------------------------------------------------

class TestResistanceZone:
    def _with_rzone(self, lo, hi, count) -> dict:
        raw = _sample()
        kl = raw["candidates"][0]["key_levels"]
        kl["resistance_zone_lo"] = lo
        kl["resistance_zone_hi"] = hi
        kl["resistance_zone_count"] = count
        return raw

    def test_rzone_absent_is_none_and_byte_identical(self):
        cf = parse_candidate_file(_sample())
        kl = cf.candidates[0].key_levels
        assert kl.resistance_zone_lo is None
        assert kl.resistance_zone_hi is None
        assert kl.resistance_zone_count is None
        out = cf.to_dict()["candidates"][0]["key_levels"]
        assert "resistance_zone_lo" not in out
        assert "resistance_zone_hi" not in out
        assert "resistance_zone_count" not in out

    def test_rzone_roundtrip(self):
        cf = parse_candidate_file(self._with_rzone(130.0, 132.0, 4))
        kl = cf.candidates[0].key_levels
        assert (
            kl.resistance_zone_lo,
            kl.resistance_zone_hi,
            kl.resistance_zone_count,
        ) == (130.0, 132.0, 4)
        kl2 = parse_candidate_file(cf.to_dict()).candidates[0].key_levels
        assert (
            kl2.resistance_zone_lo,
            kl2.resistance_zone_hi,
            kl2.resistance_zone_count,
        ) == (130.0, 132.0, 4)

    def test_rzone_independent_of_support_zone(self):
        # support_zone 과 resistance_zone 동시 present — 서로 간섭 없이 둘 다 round-trip.
        raw = self._with_rzone(130.0, 132.0, 4)
        kl_raw = raw["candidates"][0]["key_levels"]
        kl_raw["support_zone_lo"] = 95.0
        kl_raw["support_zone_hi"] = 96.0
        kl_raw["support_zone_count"] = 2
        kl = parse_candidate_file(raw).candidates[0].key_levels
        assert (kl.support_zone_lo, kl.support_zone_count) == (95.0, 2)
        assert (kl.resistance_zone_lo, kl.resistance_zone_count) == (130.0, 4)

    def test_rzone_half_zone_rejected(self):
        # all-or-nothing: prefix가 실제로 _opt_zone 검증을 탄다는 증거(lo만 → raise).
        raw = _sample()
        raw["candidates"][0]["key_levels"]["resistance_zone_lo"] = 130.0
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_rzone_lo_greater_than_hi_rejected(self):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_rzone(132.0, 130.0, 2))


# ---------------------------------------------------------------------------
# 매물대 zone (supply_zone_lo/hi/strength) — strength는 float ∈(0,1] (count 아님, Codex MF-3)
# ---------------------------------------------------------------------------

class TestSupplyZone:
    """매물대 구간: additive·byte-compat·strength(float) 별도 검증(_opt_zone count 재사용 금지)."""

    def _with_szone(self, lo, hi, strength) -> dict:
        raw = _sample()
        kl = raw["candidates"][0]["key_levels"]
        kl["supply_zone_lo"] = lo
        kl["supply_zone_hi"] = hi
        kl["supply_zone_strength"] = strength
        return raw

    def test_absent_is_none_and_byte_identical(self):
        cf = parse_candidate_file(_sample())
        kl = cf.candidates[0].key_levels
        assert kl.supply_zone_lo is None and kl.supply_zone_strength is None
        out = cf.to_dict()["candidates"][0]["key_levels"]
        assert "supply_zone_lo" not in out and "supply_zone_strength" not in out

    def test_roundtrip(self):
        cf = parse_candidate_file(self._with_szone(118.0, 121.5, 0.25))
        kl = cf.candidates[0].key_levels
        assert (kl.supply_zone_lo, kl.supply_zone_hi, kl.supply_zone_strength) == (118.0, 121.5, 0.25)
        kl2 = parse_candidate_file(cf.to_dict()).candidates[0].key_levels
        assert (kl2.supply_zone_lo, kl2.supply_zone_hi, kl2.supply_zone_strength) == (118.0, 121.5, 0.25)

    def test_partial_fields_rejected(self):
        raw = _sample()
        raw["candidates"][0]["key_levels"]["supply_zone_lo"] = 100.0  # hi/strength 누락
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    @pytest.mark.parametrize("bad", [0.0, -0.1, 1.5, "x", True])
    def test_strength_out_of_range_rejected(self, bad):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_szone(118.0, 121.5, bad))

    def test_lo_gt_hi_rejected(self):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_szone(122.0, 120.0, 0.3))


# ---------------------------------------------------------------------------
# 상한가 (limit_up_price 단일 가격) — 거리는 KeyLevels에 안 둠(상한가 마감 dist==0 드롭, Codex MAJOR)
# ---------------------------------------------------------------------------

class TestLimitUp:
    """상한가: limit_up_price 단일 optional 가격(거리는 KeyLevels에 안 둠 — 상한가 마감 dist==0이
    ranker value<=0 드롭에 걸려 계약 깨짐, Codex MAJOR). additive·byte-compat·finite>0 검증."""

    def _with_lu(self, price) -> dict:
        raw = _sample()
        raw["candidates"][0]["key_levels"]["limit_up_price"] = price
        return raw

    def test_absent_byte_identical(self):
        cf = parse_candidate_file(_sample())
        assert cf.candidates[0].key_levels.limit_up_price is None
        out = cf.to_dict()["candidates"][0]["key_levels"]
        assert "limit_up_price" not in out

    def test_roundtrip(self):
        cf = parse_candidate_file(self._with_lu(64800.0))
        assert cf.candidates[0].key_levels.limit_up_price == 64800.0
        kl2 = parse_candidate_file(cf.to_dict()).candidates[0].key_levels
        assert kl2.limit_up_price == 64800.0

    @pytest.mark.parametrize("bad", [0.0, -1.0, "x", True])
    def test_invalid_price_rejected(self, bad):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_lu(bad))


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
        assert "SWING_BREAKOUT" in c.allowed_playbooks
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

    def test_disclosure_block_risk_flag_accepted(self):
        # P0-3: DART block 등급 공시 플래그는 화이트리스트 등재 — 생산(disclosure_vote) →
        # 소비(RiskEngine DISCLOSURE_RISK hard block) 경로의 스키마 통과 계약
        raw = _sample()
        raw["candidates"][0]["risk_flags"] = ["disclosure_block"]
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].risk_flags == ("disclosure_block",)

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
        parsed = parse_candidate_file(raw)
        assert parsed.candidates[0].candidate_types == ()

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
            "SWING_BREAKOUT": {"orb_high": 126.0, "support": 121.0},
        }
        cf = parse_candidate_file(raw)
        paired = cf.candidates[0].playbook_levels["SWING_BREAKOUT"]
        assert paired.orb_high == 126.0 and paired.support == 121.0
        out = cf.to_dict()
        assert out["candidates"][0]["playbook_levels"] == {
            "SWING_BREAKOUT": {"orb_high": 126.0, "support": 121.0},
        }
        # 재파싱도 동일(계약 안정)
        assert parse_candidate_file(out).candidates[0].playbook_levels[
            "SWING_BREAKOUT"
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
        # EVENT_CONTINUATION 은 화이트리스트엔 있으나 이 후보의 allowed_playbooks 엔 없음
        raw["candidates"][0]["playbook_levels"] = {"EVENT_CONTINUATION": {"resistance": 130.0}}
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_invalid_level_value_rejected(self):
        raw = _sample()
        raw["candidates"][0]["playbook_levels"] = {"SWING_BREAKOUT": {"support": -5.0}}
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


# market_cap_usd (U3c / P-U3-3: currency-explicit USD cap for the US scanner)
# ---------------------------------------------------------------------------

class TestMarketCapUsd:
    def test_absent_parses_to_none(self):
        cf = parse_candidate_file(_sample())  # KR/older files carry no market_cap_usd
        assert cf.candidates[0].market_cap_usd is None

    def test_roundtrip(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_usd"] = 37_807_046_104.0
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].market_cap_usd == 37_807_046_104.0
        out = cf.to_dict()
        assert out["candidates"][0]["market_cap_usd"] == 37_807_046_104.0
        assert parse_candidate_file(out).candidates[0].market_cap_usd == 37_807_046_104.0

    def test_none_omitted_keeps_kr_bytes_stable(self):
        cf = parse_candidate_file(_sample())
        assert "market_cap_usd" not in cf.to_dict()["candidates"][0]

    def test_non_number_rejected(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_usd"] = "big"
        with pytest.raises(CandidateSchemaError, match="market_cap_usd"):
            parse_candidate_file(raw)

    def test_bool_rejected(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_usd"] = True
        with pytest.raises(CandidateSchemaError, match="market_cap_usd"):
            parse_candidate_file(raw)

    def test_nonpositive_rejected(self):
        raw = _sample()
        raw["candidates"][0]["market_cap_usd"] = 0
        with pytest.raises(CandidateSchemaError, match="market_cap_usd"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# sector (DK-18 S4 후속: 섹터 라벨 사실 스탬프 — 계획 계층 집중도 캡의 유일한 입력)
# ---------------------------------------------------------------------------

class TestSectorLabel:
    def test_absent_parses_to_none(self):
        cf = parse_candidate_file(_sample())   # KR/구파일은 섹터 생산자가 없다
        assert cf.candidates[0].sector is None

    def test_none_omitted_keeps_kr_bytes_stable(self):
        cf = parse_candidate_file(_sample())
        assert "sector" not in cf.to_dict()["candidates"][0]

    def test_roundtrip_preserves_the_label_verbatim(self):
        raw = _sample()
        raw["candidates"][0]["sector"] = "Health Care"   # NASDAQ 12섹터 라벨 원문
        cf = parse_candidate_file(raw)
        assert cf.candidates[0].sector == "Health Care"
        out = cf.to_dict()
        assert out["candidates"][0]["sector"] == "Health Care"
        assert parse_candidate_file(out).candidates[0].sector == "Health Care"

    def test_vocabulary_is_not_enum_locked(self):
        # 라벨 어휘는 소스별 union(scan_profile 선례) — 계약을 스캐너 enum 에 결합하지 않는다.
        raw = _sample()
        raw["candidates"][0]["sector"] = "Consumer Discretionary"
        assert parse_candidate_file(raw).candidates[0].sector == "Consumer Discretionary"

    def test_blank_is_rejected_instead_of_becoming_a_phantom_bucket(self):
        raw = _sample()
        raw["candidates"][0]["sector"] = "   "
        with pytest.raises(CandidateSchemaError, match="sector"):
            parse_candidate_file(raw)

    def test_non_string_rejected(self):
        raw = _sample()
        raw["candidates"][0]["sector"] = 7
        with pytest.raises(CandidateSchemaError, match="sector"):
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


# ---------------------------------------------------------------------------
# 매매 논리 레이어 (슬라이스 1, 2026-06-14): thesis_type/style/invalidation/
# expected_path/do_not_chase_above/thesis_text/thesis_state/thesis_days_tracked
# — additive·하위호환·화이트리스트·trade-inert
# ---------------------------------------------------------------------------

class TestTradingLogicMeta:
    """매매 논리 계약 메타: 부재 byte-동일·round-trip·화이트리스트 검증·무효값 fail-loud."""

    def _with_meta(self, **fields) -> dict:
        raw = _sample()
        raw["candidates"][0].update(fields)
        return raw

    def test_absent_is_none_and_byte_identical(self):
        # 구파일(매매논리 키 없음) → 전부 None/()·to_dict에 키 미출현(byte-동일).
        cf = parse_candidate_file(_sample())
        c = cf.candidates[0]
        assert c.thesis_type is None and c.style is None and c.expected_path is None
        assert c.invalidation == () and c.do_not_chase_above is None
        assert c.thesis_text is None and c.thesis_state is None and c.thesis_days_tracked is None
        assert c.eligible_sleeves == ()
        out = cf.to_dict()["candidates"][0]
        for k in ("thesis_type", "style", "eligible_sleeves", "invalidation", "expected_path",
                  "do_not_chase_above", "thesis_text", "thesis_state", "thesis_days_tracked"):
            assert k not in out

    def test_full_roundtrip(self):
        raw = self._with_meta(
            thesis_type="pullback_to_support_long", style="SWING",
            invalidation=["zone_break_close", "sector_rs_break"],
            expected_path="pullback_to_support_rebound", do_not_chase_above=74200.0,
            thesis_text="PULLBACK; support 72000; tracked 3d", thesis_state="READY",
            thesis_days_tracked=3,
        )
        c = parse_candidate_file(raw).candidates[0]
        assert c.thesis_type == "pullback_to_support_long" and c.style == "SWING"
        assert c.invalidation == ("zone_break_close", "sector_rs_break")
        assert c.expected_path == "pullback_to_support_rebound"
        assert c.do_not_chase_above == 74200.0 and c.thesis_state == "READY"
        assert c.thesis_days_tracked == 3
        # round-trip through to_dict is stable
        c2 = parse_candidate_file(parse_candidate_file(raw).to_dict()).candidates[0]
        assert c2.invalidation == c.invalidation and c2.thesis_type == c.thesis_type

    def test_empty_invalidation_omitted(self):
        raw = self._with_meta(invalidation=[], thesis_type="breakout_momentum_long")
        out = parse_candidate_file(raw).to_dict()["candidates"][0]
        assert "invalidation" not in out          # 빈 tuple → 생략(byte 안정)
        assert out["thesis_type"] == "breakout_momentum_long"

    def test_eligible_sleeves_roundtrip(self):
        raw = self._with_meta(eligible_sleeves=["DAY", "SWING"])
        c = parse_candidate_file(raw).candidates[0]
        assert c.eligible_sleeves == ("DAY", "SWING")
        c2 = parse_candidate_file(parse_candidate_file(raw).to_dict()).candidates[0]
        assert c2.eligible_sleeves == ("DAY", "SWING")

    def test_empty_eligible_sleeves_omitted(self):
        raw = self._with_meta(eligible_sleeves=[], style="SWING")
        out = parse_candidate_file(raw).to_dict()["candidates"][0]
        assert "eligible_sleeves" not in out       # 빈 tuple → 생략(byte 안정)
        assert out["style"] == "SWING"

    def test_unknown_eligible_sleeve_rejected(self):
        with pytest.raises(CandidateSchemaError, match="eligible_sleeves"):
            parse_candidate_file(self._with_meta(eligible_sleeves=["DAY", "SCALP"]))

    def test_eligible_sleeves_non_list_rejected(self):
        with pytest.raises(CandidateSchemaError, match="eligible_sleeves"):
            parse_candidate_file(self._with_meta(eligible_sleeves="DAY"))

    def test_eligible_sleeves_duplicate_rejected(self):
        # 집합 계약: 중복은 fail-loud(조용한 dedup 금지).
        with pytest.raises(CandidateSchemaError, match="duplicates"):
            parse_candidate_file(self._with_meta(eligible_sleeves=["DAY", "DAY"]))

    def test_unknown_thesis_type_rejected(self):
        with pytest.raises(CandidateSchemaError, match="thesis_type"):
            parse_candidate_file(self._with_meta(thesis_type="moon_long"))

    def test_unknown_style_rejected(self):
        with pytest.raises(CandidateSchemaError, match="style"):
            parse_candidate_file(self._with_meta(style="SCALP"))

    def test_unknown_invalidation_rejected(self):
        with pytest.raises(CandidateSchemaError, match="invalidation"):
            parse_candidate_file(self._with_meta(invalidation=["zone_break_close", "vibes_bad"]))

    def test_unknown_expected_path_rejected(self):
        with pytest.raises(CandidateSchemaError, match="expected_path"):
            parse_candidate_file(self._with_meta(expected_path="to_the_moon"))

    def test_unknown_thesis_state_rejected(self):
        with pytest.raises(CandidateSchemaError, match="thesis_state"):
            parse_candidate_file(self._with_meta(thesis_state="MAYBE"))

    def test_do_not_chase_non_positive_rejected(self):
        with pytest.raises(CandidateSchemaError, match="do_not_chase_above"):
            parse_candidate_file(self._with_meta(do_not_chase_above=0.0))
        with pytest.raises(CandidateSchemaError, match="do_not_chase_above"):
            parse_candidate_file(self._with_meta(do_not_chase_above=float("inf")))

    def test_thesis_days_tracked_validation(self):
        with pytest.raises(CandidateSchemaError, match="thesis_days_tracked"):
            parse_candidate_file(self._with_meta(thesis_days_tracked=-1))
        with pytest.raises(CandidateSchemaError, match="thesis_days_tracked"):
            parse_candidate_file(self._with_meta(thesis_days_tracked=True))

    def test_invalidation_must_be_list(self):
        with pytest.raises(CandidateSchemaError, match="invalidation"):
            parse_candidate_file(self._with_meta(invalidation="zone_break_close"))

    def test_thesis_text_must_be_string(self):
        with pytest.raises(CandidateSchemaError, match="thesis_text"):
            parse_candidate_file(self._with_meta(thesis_text=123))


# ---------------------------------------------------------------------------
# 2026-06-15 섀도우 기본거래 전환: 폐기된 regime 게이트 토큰 strip(legacy 후보 무파손)
# ---------------------------------------------------------------------------

class TestDeprecatedActivationStrip:
    """kospi_trend_ok / market_regime_ok는 폐기된 regime 게이트 잔재. legacy/in-flight 후보파일이
    아직 들고 있어도 reject(=스캔 PAUSE)하지 않고 조용히 strip한다(재-stamp돼도 무력 = 영구 제거)."""

    def _with_act(self, conds: list[str]) -> dict:
        raw = _sample()
        raw["candidates"][0]["activation_required"] = conds
        return raw

    def test_deprecated_token_stripped_not_rejected(self):
        cf = parse_candidate_file(self._with_act(["spread_ok", "kospi_trend_ok", "rvol_confirm"]))
        ar = cf.candidates[0].activation_required
        assert "kospi_trend_ok" not in ar          # 폐기 토큰 drop
        assert ar == ("spread_ok", "rvol_confirm")  # 유효 토큰은 순서보존

    def test_market_regime_ok_also_stripped(self):
        cf = parse_candidate_file(self._with_act(["market_regime_ok", "spread_ok"]))
        assert cf.candidates[0].activation_required == ("spread_ok",)

    def test_only_deprecated_tokens_yields_empty(self):
        cf = parse_candidate_file(self._with_act(["kospi_trend_ok", "market_regime_ok"]))
        assert cf.candidates[0].activation_required == ()

    def test_genuinely_unknown_token_still_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="unknown value"):
            parse_candidate_file(self._with_act(["spread_ok", "not_a_real_condition"]))


# ---------------------------------------------------------------------------
# 매매 시나리오(Action 슬라이스) — 계약 roundtrip·하위호환·검증 (Codex MINOR-2)
# ---------------------------------------------------------------------------

class TestScenarioContract:
    def _with_scenario(self, **fields) -> dict:
        raw = _sample()
        raw["candidates"][0].update(fields)
        return raw

    def test_scenario_roundtrip(self):
        cf = parse_candidate_file(self._with_scenario(
            scenario_entry=80000.0, scenario_stop=73000.0, scenario_target=88000.0,
            scenario_rr=1.14, scenario_basis="breakout_level",
        ))
        c = cf.candidates[0]
        assert (c.scenario_entry, c.scenario_stop, c.scenario_target, c.scenario_rr) == \
            (80000.0, 73000.0, 88000.0, 1.14)
        assert c.scenario_basis == "breakout_level"
        # to_dict 라운드트립 byte-동일
        assert parse_candidate_file(cf.to_dict()).candidates[0].scenario_entry == 80000.0

    def test_scenario_absent_omitted_byte_identical(self):
        cf = parse_candidate_file(_sample())
        c = cf.candidates[0]
        assert c.scenario_entry is None and c.scenario_basis is None
        out = cf.to_dict()["candidates"][0]
        assert not any(k.startswith("scenario_") for k in out)  # 구파일 byte-동일

    def test_scenario_invalid_basis_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="scenario_basis"):
            parse_candidate_file(self._with_scenario(scenario_basis="not_a_basis"))

    def test_scenario_gap_reason_roundtrip(self):
        """SL4 D3-6: scenario_gap_reason additive-optional·화이트리스트·라운드트립(honest-None 사유)."""
        cf = parse_candidate_file(self._with_scenario(scenario_gap_reason="no_entry_level"))
        c = cf.candidates[0]
        assert c.scenario_gap_reason == "no_entry_level"
        assert cf.to_dict()["candidates"][0]["scenario_gap_reason"] == "no_entry_level"
        assert parse_candidate_file(cf.to_dict()).candidates[0].scenario_gap_reason == "no_entry_level"

    def test_scenario_gap_reason_absent_omitted(self):
        c = parse_candidate_file(_sample()).candidates[0]
        assert c.scenario_gap_reason is None  # 구파일 → None(하위호환)

    def test_scenario_gap_reason_invalid_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="scenario_gap_reason"):
            parse_candidate_file(self._with_scenario(scenario_gap_reason="not_a_reason"))

    @pytest.mark.parametrize("bad", [0.0, -1.0, "x", True])
    def test_scenario_nonpositive_or_nonnumber_fails(self, bad):
        with pytest.raises(CandidateSchemaError, match="scenario_entry"):
            parse_candidate_file(self._with_scenario(scenario_entry=bad))


# ---------------------------------------------------------------------------
# board 태그(안 B board별 레짐 라우팅 축) — additive-optional·roundtrip·검증
# ---------------------------------------------------------------------------

class TestBoardTag:
    def _with_board(self, board) -> dict:
        raw = _sample()
        raw["candidates"][0]["board"] = board
        return raw

    def test_board_roundtrip(self):
        cf = parse_candidate_file(self._with_board("KOSDAQ"))
        assert cf.candidates[0].board == "KOSDAQ"
        # to_dict 라운드트립 byte-동일(재파싱 후에도 유지)
        out = cf.to_dict()["candidates"][0]
        assert out["board"] == "KOSDAQ"
        assert parse_candidate_file(cf.to_dict()).candidates[0].board == "KOSDAQ"

    def test_board_kospi(self):
        cf = parse_candidate_file(self._with_board("KOSPI"))
        assert cf.candidates[0].board == "KOSPI"

    def test_board_absent_omitted_byte_identical(self):
        # 구파일(board 미지정) = 하위호환: field None + to_dict 키 부재(byte-동일)
        cf = parse_candidate_file(_sample())
        c = cf.candidates[0]
        assert c.board is None
        out = cf.to_dict()["candidates"][0]
        assert "board" not in out

    def test_board_unknown_value_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="board"):
            parse_candidate_file(self._with_board("NASDAQ"))

    def test_board_none_explicit_is_absent(self):
        cf = parse_candidate_file(self._with_board(None))
        assert cf.candidates[0].board is None
        assert "board" not in cf.to_dict()["candidates"][0]


# ---------------------------------------------------------------------------
# ApproachFacts (W3-4: 레벨 접근 성격 raw facts — rvol·buy_strength_pct·
# nearest_level_dist_atr) — additive·back-compat·판정 라벨 없음·무효값 fail-loud
# ---------------------------------------------------------------------------

class TestApproachFacts:
    """접근 성격 fact 블록: 부재 byte-동일·round-trip·부분 방출·검증 fail-loud."""

    def _with_af(self, **facts) -> dict:
        raw = _sample()
        raw["candidates"][0]["approach_facts"] = facts
        return raw

    def test_absent_is_empty_and_byte_identical(self):
        # 구파일(approach_facts 키 없음) → 빈 ApproachFacts(전부 None)·to_dict 에 키 미출현(byte-동일).
        cf = parse_candidate_file(_sample())
        af = cf.candidates[0].approach_facts
        assert af.rvol is None and af.buy_strength_pct is None
        assert af.nearest_level_dist_atr is None
        assert "approach_facts" not in cf.to_dict()["candidates"][0]

    def test_roundtrip(self):
        cf = parse_candidate_file(
            self._with_af(rvol=2.5, buy_strength_pct=63.4, nearest_level_dist_atr=1.2)
        )
        af = cf.candidates[0].approach_facts
        assert af.rvol == 2.5 and af.buy_strength_pct == 63.4
        assert af.nearest_level_dist_atr == 1.2
        out = cf.to_dict()["candidates"][0]["approach_facts"]
        assert out == {"rvol": 2.5, "buy_strength_pct": 63.4, "nearest_level_dist_atr": 1.2}
        reparsed = parse_candidate_file(cf.to_dict()).candidates[0].approach_facts
        assert reparsed.nearest_level_dist_atr == 1.2

    def test_partial_emission_omits_none_facts(self):
        # honest 부분 방출: buy_strength_pct 만 부재(게이팅) → 나머지만 직렬화(None 키 생략).
        cf = parse_candidate_file(self._with_af(rvol=1.8, nearest_level_dist_atr=0.4))
        out = cf.to_dict()["candidates"][0]["approach_facts"]
        assert out == {"rvol": 1.8, "nearest_level_dist_atr": 0.4}
        assert "buy_strength_pct" not in out

    def test_all_none_block_omitted(self):
        # 명시적 빈 dict → 블록 전체 생략(byte-동일).
        out = parse_candidate_file(self._with_af()).to_dict()["candidates"][0]
        assert "approach_facts" not in out

    def test_zero_rvol_allowed(self):
        # 거래 없는 종목의 rvol=0 은 정직값(≥0 허용, >0 강제 아님).
        cf = parse_candidate_file(self._with_af(rvol=0.0))
        assert cf.candidates[0].approach_facts.rvol == 0.0
        assert cf.to_dict()["candidates"][0]["approach_facts"]["rvol"] == 0.0

    def test_negative_rvol_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match=r"approach_facts\.rvol"):
            parse_candidate_file(self._with_af(rvol=-1.0))

    def test_negative_dist_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="nearest_level_dist_atr"):
            parse_candidate_file(self._with_af(nearest_level_dist_atr=-0.1))

    def test_buy_strength_out_of_range_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="buy_strength_pct"):
            parse_candidate_file(self._with_af(buy_strength_pct=140.0))

    def test_buy_strength_bool_rejected(self):
        with pytest.raises(CandidateSchemaError, match="buy_strength_pct"):
            parse_candidate_file(self._with_af(buy_strength_pct=True))

    def test_non_object_block_fails_loud(self):
        raw = _sample()
        raw["candidates"][0]["approach_facts"] = [1, 2, 3]
        with pytest.raises(CandidateSchemaError, match="approach_facts"):
            parse_candidate_file(raw)


# ---------------------------------------------------------------------------
# 후보 결정론 등급 candidate_grade (DK-18 S7(b)) — additive·구파일 byte-동일·fail-loud
# ---------------------------------------------------------------------------

class TestCandidateGradeContract:
    """등급 블록: 부재 = 구파일 byte-동일 · 어휘 화이트리스트 · 판정 계약 동결."""

    def _with_grade(self, **over) -> dict:
        raw = _sample()
        block = {
            "grade": "A",
            "axes_hit": ["SCREENER_HIT", "CANDIDATE_TYPES", "SUPPORT_CONFLUENCE"],
            "axes_missing": ["LEADERSHIP"],
            "basis": "UNMEASURED_PRIOR",
            "measurement_contract": {
                "metric": "rank_ic_spearman", "horizon_days": 21,
                "basis": "NEXT_OPEN_TO_CLOSE", "observation_unit": "MONTH",
                "min_observations": 12, "min_abs_t": 2.0,
            },
        }
        block.update(over)
        raw["candidates"][0]["candidate_grade"] = block
        return raw

    def test_absent_is_none_and_key_omitted(self):
        cf = parse_candidate_file(_sample())
        assert cf.candidates[0].candidate_grade is None
        assert "candidate_grade" not in cf.to_dict()["candidates"][0]

    def test_roundtrip_preserves_axes_and_contract(self):
        cf = parse_candidate_file(self._with_grade())
        g = cf.candidates[0].candidate_grade
        assert g is not None and g.grade == "A"
        assert g.axes_hit == ("SCREENER_HIT", "CANDIDATE_TYPES", "SUPPORT_CONFLUENCE")
        assert g.axes_missing == ("LEADERSHIP",)
        again = parse_candidate_file(cf.to_dict()).candidates[0].candidate_grade
        assert again == g

    def test_unknown_grade_or_basis_is_fail_loud(self):
        for bad in ({"grade": "S"}, {"grade": None}, {"basis": "VALIDATED"}):
            with pytest.raises(CandidateSchemaError):
                parse_candidate_file(self._with_grade(**bad))

    def test_axes_must_be_string_lists(self):
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_grade(axes_hit=[1, 2]))
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(self._with_grade(axes_missing="LEADERSHIP"))

    def test_past_contract_is_preserved_not_overwritten(self):
        """과거 파일은 **그 시점 계약**으로 정산돼야 한다 — 현행 기본값으로 덮어쓰지 않는다."""
        old = self._with_grade(measurement_contract={"horizon_days": 5, "min_observations": 6})
        g = parse_candidate_file(old).candidates[0].candidate_grade
        assert g.measurement_contract.horizon_days == 5
        assert g.measurement_contract.min_observations == 6
        assert g.measurement_contract.basis == "NEXT_OPEN_TO_CLOSE"   # 미기재 필드는 기본값

    def test_contract_basis_matches_sc2_forward_ssot(self):
        """basis 리터럴 드리프트 가드 — SC-2 forward 정본과 같은 문자열이어야 한다."""
        from stockbot.learning.measurement.core_screen_forward import BASIS_NEXT_OPEN_TO_CLOSE
        from stockbot.shared.contracts.candidate_schema import GradeMeasurementContract

        assert GradeMeasurementContract().basis == BASIS_NEXT_OPEN_TO_CLOSE

    def test_grade_is_not_a_trade_input_in_the_contract_surface(self):
        """등급이 계약의 금지 필드(action/buy/…)를 만들지 않고, 진입 필드도 안 건드린다."""
        cf = parse_candidate_file(self._with_grade())
        item = cf.to_dict()["candidates"][0]
        assert set(item["candidate_grade"]) == {
            "grade", "axes_hit", "axes_missing", "basis", "measurement_contract",
        }
        base = parse_candidate_file(_sample()).to_dict()["candidates"][0]
        assert {k: v for k, v in item.items() if k != "candidate_grade"} == base


# ---------------------------------------------------------------------------
# STR-3(2026-09-15) 단타 폐기: 폐기된 candidate_type / style 토큰 strip(legacy 후보 무파손)
# ---------------------------------------------------------------------------

class TestDeprecatedCandidateTypeStrip:
    """INTRADAY_* candidate_types 와 style="DAY"는 폐기된 단타 축의 잔재. 생산자는 제거됐지만
    data/observe/candidates/KR_INTRADAY_*.json 등 이미 기록된 파일이 들고 있다. 화이트리스트에서
    하드 제거하면 그 파일이 CandidateSchemaError -> scenario_intake schema_violation -> 당일 후보
    전체 무시 + 측정 reader '손상' 오라벨이 되므로 activation_required 와 같은 규율로 strip 한다."""

    def _raw(self, types: list[str], style: str | None = None) -> dict:
        raw = _sample()
        raw["candidates"][0]["candidate_types"] = types
        if style is not None:
            raw["candidates"][0]["style"] = style
        return raw

    def test_legacy_intraday_file_shape_parses(self):
        # 실 파일 형상(KR_INTRADAY_2026-09-15.json): candidate_types 에 INTRADAY_ORB,
        # style="DAY" 가 공존한다.
        cf = parse_candidate_file(
            self._raw(["INTRADAY_ORB", "SWING_PULLBACK", "INTRADAY_MOMENTUM"], style="DAY")
        )
        item = cf.candidates[0]
        assert item.candidate_types == ("SWING_PULLBACK",)  # 폐기 타입 drop, 순서보존
        assert item.style is None                            # 폐기 지평 → 미태깅

    def test_only_deprecated_types_yields_empty(self):
        cf = parse_candidate_file(self._raw(["INTRADAY_ORB", "INTRADAY_VWAP"]))
        assert cf.candidates[0].candidate_types == ()

    def test_strip_is_counted_in_log(self, caplog):
        import logging

        with caplog.at_level(logging.INFO):
            parse_candidate_file(self._raw(["INTRADAY_ORB", "SWING_TREND"], style="DAY"))
        msgs = [r.getMessage() for r in caplog.records]
        assert "candidate_types_deprecated_stripped" in msgs
        assert "style_deprecated_stripped" in msgs

    def test_genuinely_unknown_type_still_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="unknown value"):
            parse_candidate_file(self._raw(["SWING_TREND", "NOT_A_REAL_TYPE"]))

    def test_genuinely_unknown_style_still_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="unknown value"):
            parse_candidate_file(self._raw(["SWING_TREND"], style="SCALP"))


class TestDeprecatedPlaybookStrip:
    """INTRADAY_* 플레이북도 같은 폐기 축(STR-3). allowed_playbooks·playbook_levels 양쪽에서 strip
    하지 않으면 구 후보파일이 그대로 CandidateSchemaError 라 candidate_types strip 만으로는
    '파일 통째 무시'가 안 풀린다(KR_INTRADAY_2026-09-15.json 실측)."""

    def _raw(self, playbooks: list[str], levels: dict | None = None) -> dict:
        raw = _sample()
        raw["candidates"][0]["allowed_playbooks"] = playbooks
        if levels is not None:
            raw["candidates"][0]["playbook_levels"] = levels
        return raw

    def test_deprecated_playbook_and_its_levels_stripped(self):
        cf = parse_candidate_file(
            self._raw(
                ["INTRADAY_ORB", "SWING_BREAKOUT", "INTRADAY_VWAP_RECLAIM"],
                levels={
                    "INTRADAY_ORB": {"orb_high": 126.0},
                    "SWING_BREAKOUT": {"prior_high": 128.4},
                },
            )
        )
        item = cf.candidates[0]
        assert item.allowed_playbooks == ("SWING_BREAKOUT",)
        assert set(item.playbook_levels) == {"SWING_BREAKOUT"}

    def test_all_deprecated_yields_empty_not_error(self):
        cf = parse_candidate_file(self._raw(["INTRADAY_ORB", "INTRADAY_MOMENTUM_CHASE"]))
        assert cf.candidates[0].allowed_playbooks == ()

    def test_unknown_playbook_still_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="unknown value"):
            parse_candidate_file(self._raw(["SWING_BREAKOUT", "NOT_A_PLAYBOOK"]))

    def test_live_playbook_levels_key_outside_allowed_still_fails_loud(self):
        with pytest.raises(CandidateSchemaError, match="not in allowed_playbooks"):
            parse_candidate_file(
                self._raw(["SWING_BREAKOUT"], levels={"WYCKOFF_SPRING": {"support": 1.0}})
            )
