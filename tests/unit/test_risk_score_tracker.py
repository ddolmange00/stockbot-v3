"""Tests for RiskScoreTracker -- dynamic percentile threshold."""
from __future__ import annotations

from pathlib import Path

from stockbot.risk.risk_score_tracker import RiskScoreTracker

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def _tracker(tmp_path: Path) -> RiskScoreTracker:
    return RiskScoreTracker(tmp_path / "risk_score_log.jsonl")


def _fill(tracker: RiskScoreTracker, scores: list[float], date: str = "2026-05-29") -> None:
    for score in scores:
        tracker.record("005930", score, date)


# ---------------------------------------------------------------------------
# record + sample_count
# ---------------------------------------------------------------------------

def test_record_creates_file(tmp_path: Path):
    t = _tracker(tmp_path)
    t.record("005930", 25.0, "2026-05-29")
    # D4: record 는 trading_date 날짜파티션에 쓴다(legacy 단일 파일 아님). sample_count 는 span 으로 읽음.
    assert (tmp_path / "risk_score_log-2026-05-29.jsonl").exists()
    assert not (tmp_path / "risk_score_log.jsonl").exists()
    assert t.sample_count() == 1


def test_sample_count_empty(tmp_path: Path):
    t = _tracker(tmp_path)
    assert t.sample_count() == 0


def test_sample_count_after_records(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [10.0, 20.0, 30.0])
    assert t.sample_count() == 3


# ---------------------------------------------------------------------------
# Cold start / fallback
# ---------------------------------------------------------------------------
