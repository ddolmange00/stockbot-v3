"""Tests for RiskScoreTracker -- dynamic percentile threshold."""
from __future__ import annotations

from pathlib import Path

from engine.risk.risk_score_tracker import RiskScoreTracker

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

def test_fallback_when_no_file(tmp_path: Path):
    t = _tracker(tmp_path)
    assert t.get_dynamic_threshold(fallback=42.0) == 42.0


def test_fallback_when_below_min_samples(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [10.0, 20.0])  # 2 records < default min_samples=20
    assert t.get_dynamic_threshold(fallback=99.0) == 99.0


def test_fallback_at_exact_min_samples_minus_one(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, list(range(19)))  # 19 records < min_samples=20
    assert t.get_dynamic_threshold(min_samples=20, fallback=55.0) == 55.0


def test_dynamic_when_at_min_samples(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, list(range(20)))  # exactly 20 records
    result = t.get_dynamic_threshold(min_samples=20, fallback=999.0)
    assert result != 999.0  # dynamic path taken


# ---------------------------------------------------------------------------
# Percentile correctness
# ---------------------------------------------------------------------------

def test_p50_median(tmp_path: Path):
    t = _tracker(tmp_path)
    # scores 0..99, sorted → p50 index = int(50/100 * 100) = 50 → value 50
    _fill(t, list(range(100)))
    result = t.get_dynamic_threshold(percentile=50.0, window=200, min_samples=10)
    assert result == 50.0


def test_p0_returns_minimum(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, list(range(100)))
    result = t.get_dynamic_threshold(percentile=0.0, window=200, min_samples=10)
    assert result == 0.0


def test_p100_returns_maximum(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, list(range(100)))
    result = t.get_dynamic_threshold(percentile=100.0, window=200, min_samples=10)
    assert result == 99.0


def test_p75(tmp_path: Path):
    t = _tracker(tmp_path)
    # scores 0..99 → p75 index = int(75/100 * 100) = 75 → value 75
    _fill(t, list(range(100)))
    result = t.get_dynamic_threshold(percentile=75.0, window=200, min_samples=10)
    assert result == 75.0


# ---------------------------------------------------------------------------
# Window truncation
# ---------------------------------------------------------------------------

def test_window_uses_only_last_n(tmp_path: Path):
    t = _tracker(tmp_path)
    # Old records: high scores (80-99), recent records: low scores (0-19)
    _fill(t, [float(x) for x in range(80, 100)])   # 20 old high scores
    _fill(t, [float(x) for x in range(0, 20)])     # 20 recent low scores
    # window=20 → only last 20 records (0-19), p50 should be ~10
    result = t.get_dynamic_threshold(percentile=50.0, window=20, min_samples=10)
    # sorted [0..19], p50 index = int(0.5 * 20) = 10 → value 10
    assert result == 10.0


def test_window_larger_than_log_uses_all(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [10.0, 20.0, 30.0, 40.0, 50.0])
    # window=1000 > 5 records → should use all 5, but 5 < min_samples=20 → fallback
    result = t.get_dynamic_threshold(window=1000, min_samples=20, fallback=77.0)
    assert result == 77.0


# ---------------------------------------------------------------------------
# Resilience: corrupt JSONL
# ---------------------------------------------------------------------------

def test_corrupt_jsonl_returns_fallback(tmp_path: Path):
    log_path = tmp_path / "risk_score_log.jsonl"
    log_path.write_text('{"risk_score": 10.0}\nnot valid json{{{\n')
    t = RiskScoreTracker(log_path)
    result = t.get_dynamic_threshold(fallback=88.0)
    assert result == 88.0


# ---------------------------------------------------------------------------
# Resilience: record with missing/invalid risk_score field is skipped
# ---------------------------------------------------------------------------

def test_records_missing_risk_score_skipped(tmp_path: Path):
    import json
    log_path = tmp_path / "risk_score_log.jsonl"
    # write 25 valid + 5 invalid records (the log stores the metric under "value")
    with log_path.open("w") as fh:
        for i in range(25):
            fh.write(json.dumps({"metric": "risk_score", "value": float(i), "symbol": "X", "trading_date": "2026-05-29"}) + "\n")
        for _ in range(5):
            fh.write(json.dumps({"symbol": "X", "trading_date": "2026-05-29"}) + "\n")  # no value
    t = RiskScoreTracker(log_path)
    # 25 valid records ≥ min_samples=20 → dynamic path
    result = t.get_dynamic_threshold(min_samples=20, fallback=999.0)
    assert result != 999.0


# ---------------------------------------------------------------------------
# Dynamic threshold shifts with market regime
# ---------------------------------------------------------------------------

def test_high_volatility_raises_threshold(tmp_path: Path):
    """In a high-volatility regime, the dynamic threshold rises so ENTER_NOW is harder."""
    t_calm = _tracker(tmp_path / "calm")
    t_choppy = _tracker(tmp_path / "choppy")
    # calm market: risk_scores mostly 5-25
    _fill(t_calm, [float(x) for x in range(5, 105, 4)])   # 25 scores ~5..101
    # choppy market: risk_scores mostly 40-80
    _fill(t_choppy, [float(x) for x in range(40, 140, 4)])  # 25 scores ~40..136 (capped logic in engine)
    threshold_calm = t_calm.get_dynamic_threshold(min_samples=20)
    threshold_choppy = t_choppy.get_dynamic_threshold(min_samples=20)
    assert threshold_choppy > threshold_calm
