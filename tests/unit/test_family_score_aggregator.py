"""Tests for v3_discord/scanner/family_score_aggregator.py."""

from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.strategies.ranking.family_score_aggregator import aggregate


def _make_candidate(votes: list[SpecialistVote]) -> ScoredCandidate:
    bar = BarData(
        symbol="005930", trading_date="2026-05-29",
        open=75000.0, high=76000.0, low=74000.0, close=75500.0,
        volume=2_000_000, market_cap_krw=500_000_000_000_000,
        avg_volume_20=1_000_000.0, atr_14=1000.0, rvol=2.0,
    )
    scout = ScoutResult(symbol="005930", bar=bar, scout_score=60.0, rvol_score=20.0, level_proximity_score=30.0)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"])
    return ScoredCandidate(classified=classified, specialist_votes=votes)


class TestAggregate:
    def test_max_not_average(self):
        """The critical invariant: aggregate uses MAX, not average."""
        votes = [
            SpecialistVote("A", family_scores={"volume": 80.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
            SpecialistVote("B", family_scores={"volume": 40.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        candidate = _make_candidate(votes)
        result = aggregate(candidate)
        # MAX = 80, average would be 60 — must be 80
        assert result.volume == 80.0, f"expected 80 (max), got {result.volume} (would be 60 if averaging)"

    def test_zero_default_for_missing_family(self):
        votes = [
            SpecialistVote("A", family_scores={"volume": 70.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        candidate = _make_candidate(votes)
        result = aggregate(candidate)
        assert result.liquidity == 0.0
        assert result.trend == 0.0
        assert result.level == 0.0

    def test_risk_score_inverted(self):
        """Risk score is inverted: specialist reports risk_level=80 → stored as 20 (safety)."""
        votes = [
            SpecialistVote("A", family_scores={"risk": 80.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        candidate = _make_candidate(votes)
        result = aggregate(candidate)
        # 100 - 80 = 20
        assert result.risk == 20.0

    def test_no_votes_all_zeros_including_risk(self):
        candidate = _make_candidate([])
        result = aggregate(candidate)
        # risk 미측정(어떤 vote도 risk 안 냄) → 100 날조 금지, 0 유지(§6.7, Codex). 측정된
        # 안전성 신호 없음을 만점으로 둔갑시키지 않는다.
        assert result.risk == 0.0
        assert result.volume == 0.0
        assert result.liquidity == 0.0

    def test_risk_not_inverted_when_unmeasured(self):
        """risk vote가 없으면 invert 안 함(0 유지). volume만 있는 후보."""
        votes = [
            SpecialistVote("A", family_scores={"volume": 60.0}, votes=[], key_levels={},
                           activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        result = aggregate(_make_candidate(votes))
        assert result.risk == 0.0  # 미측정 → 가짜 안전성 100 금지
        assert result.volume == 60.0

    def test_multiple_families_across_votes(self):
        votes = [
            SpecialistVote("A", family_scores={"liquidity": 60.0, "volume": 40.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
            SpecialistVote("B", family_scores={"liquidity": 30.0, "trend": 75.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        candidate = _make_candidate(votes)
        result = aggregate(candidate)
        assert result.liquidity == 60.0  # max(60, 30)
        assert result.volume == 40.0     # only from A
        assert result.trend == 75.0      # only from B

    def test_scores_are_0_to_100(self):
        votes = [
            SpecialistVote("A", family_scores=dict.fromkeys(["liquidity", "volume", "trend", "level", "event", "regime", "playbook"], 50.0), votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        candidate = _make_candidate(votes)
        result = aggregate(candidate)
        for val in result.to_dict().values():
            assert 0.0 <= val <= 100.0

    def test_ignores_unknown_family(self):
        votes = [
            SpecialistVote("A", family_scores={"unknown_family": 99.0, "volume": 55.0}, votes=[], key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[]),
        ]
        candidate = _make_candidate(votes)
        result = aggregate(candidate)
        assert result.volume == 55.0
        # unknown_family should not appear in result (EngineFamilyScores has fixed fields)
        assert not hasattr(result, "unknown_family")
