"""Tests for the generic DynamicThresholdTracker."""
from __future__ import annotations

import json
from pathlib import Path

from stockbot.learning.measurement.dynamic_threshold import (
    DynamicThresholdTracker,
    ThresholdDirection,
)


def _tracker(
    tmp_path: Path,
    *,
    metric: str = "rvol",
    direction: ThresholdDirection = ThresholdDirection.ABOVE,
) -> DynamicThresholdTracker:
    return DynamicThresholdTracker(metric, tmp_path / f"{metric}_log.jsonl", direction=direction)


def _fill(t: DynamicThresholdTracker, values: list[float]) -> None:
    for v in values:
        t.record(v, symbol="005930", trading_date="2026-05-29")


# --------------------------------------------------------------------------- #
# record / sample_count / metadata
# --------------------------------------------------------------------------- #

def test_record_writes_metric_and_value(tmp_path: Path):
    t = _tracker(tmp_path)
    t.record(2.5, symbol="005930", trading_date="2026-05-29")
    rec = json.loads((tmp_path / "rvol_log.jsonl").read_text(encoding="utf-8").strip())
    assert rec["metric"] == "rvol"
    assert rec["value"] == 2.5
    assert rec["symbol"] == "005930"


def test_metric_name_and_direction_exposed(tmp_path: Path):
    t = _tracker(tmp_path, metric="atr_mult", direction=ThresholdDirection.BELOW)
    assert t.metric_name == "atr_mult"
    assert t.direction is ThresholdDirection.BELOW


def test_sample_count(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [1.0, 2.0, 3.0])
    assert t.sample_count() == 3


def test_sample_count_missing_file(tmp_path: Path):
    assert _tracker(tmp_path).sample_count() == 0


# --------------------------------------------------------------------------- #
# percentile correctness
# --------------------------------------------------------------------------- #

def test_p50_median(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [float(x) for x in range(100)])
    assert t.get_threshold(percentile=50.0, window=200, min_samples=10, fallback=0.0) == 50.0


def test_p65(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [float(x) for x in range(100)])
    # idx = int(0.65 * 100) = 65 -> value 65
    assert t.get_threshold(percentile=65.0, window=200, min_samples=10, fallback=0.0) == 65.0


def test_window_uses_only_last_n(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [float(x) for x in range(80, 100)])  # 20 old high
    _fill(t, [float(x) for x in range(0, 20)])    # 20 recent low
    # window=20 -> only last 20 (0..19), p50 idx=int(0.5*20)=10 -> 10
    assert t.get_threshold(percentile=50.0, window=20, min_samples=10, fallback=-1.0) == 10.0


# --------------------------------------------------------------------------- #
# cold start
# --------------------------------------------------------------------------- #

def test_cold_start_fallback(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [1.0, 2.0])
    assert t.get_threshold(percentile=50.0, window=200, min_samples=20, fallback=1.2) == 1.2


def test_cold_start_fallback_is_clamped_to_floor(tmp_path: Path):
    t = _tracker(tmp_path)  # empty
    # fallback below floor -> floor wins even on cold start
    assert t.get_threshold(
        percentile=50.0, window=200, min_samples=20, fallback=0.5, floor=1.2
    ) == 1.2


# --------------------------------------------------------------------------- #
# floor / ceiling clamps
# --------------------------------------------------------------------------- #

def test_floor_raises_low_percentile(tmp_path: Path):
    t = _tracker(tmp_path)
    # calm regime: all values well below the floor
    _fill(t, [0.8 + 0.01 * x for x in range(50)])  # ~0.8..1.29
    raw = t.get_threshold(percentile=65.0, window=200, min_samples=10, fallback=0.0)
    floored = t.get_threshold(percentile=65.0, window=200, min_samples=10, fallback=0.0, floor=1.2)
    assert raw < 1.2
    assert floored == 1.2


def test_ceiling_caps_high_percentile(tmp_path: Path):
    t = _tracker(tmp_path, metric="risk_score", direction=ThresholdDirection.BELOW)
    _fill(t, [float(x) for x in range(50, 100)])  # high regime 50..99
    capped = t.get_threshold(
        percentile=90.0, window=200, min_samples=10, fallback=0.0, ceiling=60.0
    )
    assert capped == 60.0


def test_floor_inactive_when_percentile_above(tmp_path: Path):
    t = _tracker(tmp_path)
    _fill(t, [float(x) for x in range(2, 8)] * 5)  # values 2..7, p50 ~4
    val = t.get_threshold(percentile=50.0, window=200, min_samples=10, fallback=0.0, floor=1.2)
    assert val > 1.2  # floor does not interfere


# --------------------------------------------------------------------------- #
# direction-aware meets()
# --------------------------------------------------------------------------- #

def test_meets_above(tmp_path: Path):
    t = _tracker(tmp_path, direction=ThresholdDirection.ABOVE)
    assert t.meets(2.0, 1.5) is True
    assert t.meets(1.5, 1.5) is True   # boundary inclusive
    assert t.meets(1.0, 1.5) is False


def test_meets_below(tmp_path: Path):
    t = _tracker(tmp_path, metric="risk_score", direction=ThresholdDirection.BELOW)
    assert t.meets(20.0, 30.0) is True
    assert t.meets(30.0, 30.0) is True  # boundary inclusive
    assert t.meets(40.0, 30.0) is False


# --------------------------------------------------------------------------- #
# resilience
# --------------------------------------------------------------------------- #

def test_corrupt_jsonl_returns_fallback(tmp_path: Path):
    log_path = tmp_path / "rvol_log.jsonl"
    log_path.write_text('{"value": 1.0}\nnot valid json{{{\n')
    t = DynamicThresholdTracker("rvol", log_path)
    assert t.get_threshold(percentile=50.0, window=200, min_samples=1, fallback=8.8) == 8.8


def test_non_numeric_values_skipped(tmp_path: Path):
    log_path = tmp_path / "rvol_log.jsonl"
    with log_path.open("w") as fh:
        for i in range(25):
            fh.write(json.dumps({"metric": "rvol", "value": float(i)}) + "\n")
        for _ in range(5):
            fh.write(json.dumps({"metric": "rvol", "value": True}) + "\n")  # bool skipped
            fh.write(json.dumps({"metric": "rvol"}) + "\n")                  # missing skipped
    t = DynamicThresholdTracker("rvol", log_path)
    # 25 valid >= min_samples
    assert t.get_threshold(percentile=50.0, window=200, min_samples=20, fallback=999.0) != 999.0


# --------------------------------------------------------------------------- #
# D4 날짜파티션 + span read (threshold 불변)
# --------------------------------------------------------------------------- #

def test_record_partition_date_writes_dated_file(tmp_path: Path):
    t = _tracker(tmp_path)
    t.record(2.5, partition_date="2026-05-29", symbol="005930")
    assert (tmp_path / "rvol_log-2026-05-29.jsonl").exists()
    assert not (tmp_path / "rvol_log.jsonl").exists()  # legacy 미생성


def test_sample_count_spans_partitions(tmp_path: Path):
    t = _tracker(tmp_path)
    t.record(1.0, partition_date="2026-05-29")
    t.record(2.0, partition_date="2026-05-30")
    t.record(3.0, partition_date="2026-05-30")
    assert t.sample_count() == 3  # 두 파티션 합산


def test_threshold_invariant_partitioned_vs_single(tmp_path: Path):
    # 같은 값들을 (a)legacy 단일 파일 (b)여러 날짜파티션 으로 기록 → threshold 동일(span read 불변).
    vals = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]
    single = _tracker(tmp_path / "a")
    (tmp_path / "a").mkdir()
    for v in vals:
        single.record(v)  # partition_date=None → legacy 단일
    part = _tracker(tmp_path / "b")
    (tmp_path / "b").mkdir()
    for i, v in enumerate(vals):
        # chronological 순서를 날짜로 보존(앞 4개 day1·뒤 4개 day2)
        part.record(v, partition_date="2026-05-29" if i < 4 else "2026-05-30")
    kw = {"percentile": 50.0, "window": 100, "min_samples": 4, "fallback": 0.0}
    assert single.get_threshold(**kw) == part.get_threshold(**kw)
    assert single.sample_count() == part.sample_count() == 8


def test_span_reads_legacy_plus_dated(tmp_path: Path):
    # 전환: legacy 단일(옛 기록) + 신규 날짜파티션 둘 다 span 에 포함.
    t = _tracker(tmp_path)
    t.record(1.0)  # legacy
    t.record(2.0, partition_date="2026-05-30")  # dated
    assert t.sample_count() == 2
