"""flow D4 — 공통 날짜파티션 헬퍼 (trade.shared.utils.log_partition).

파일명 규약·span-glob·record-ts 자기-라우팅(alerts/reconciliation cross-midnight). 결정론.
"""
from __future__ import annotations

import json
from pathlib import Path

import pytest

from stockbot.shared.utils.log_partition import (
    append_dated_jsonl,
    dated_log_filename,
    dated_log_partition_paths,
    dated_partition_path,
    kst_partition_date,
)


# ----------------------------------------------------------------------------- dated_log_filename
def test_filename_none_is_legacy():
    assert dated_log_filename("alerts", None) == "alerts.jsonl"


def test_filename_date_partitioned():
    assert dated_log_filename("risk_score_log", "2026-06-29") == "risk_score_log-2026-06-29.jsonl"


@pytest.mark.parametrize("bad", ["2026-6-29", "20260629", "x", ""])
def test_filename_invalid_raises(bad):
    with pytest.raises(ValueError, match="YYYY-MM-DD"):
        dated_log_filename("alerts", bad)


# ----------------------------------------------------------------------------- partition paths
def test_partition_paths_legacy_and_dated_sorted(tmp_path: Path):
    for name in ["alerts.jsonl", "alerts-2026-06-30.jsonl", "alerts-2026-06-28.jsonl",
                 "reconciliation_log-2026-06-29.jsonl"]:
        (tmp_path / name).write_text("", encoding="utf-8")
    got = [p.name for p in dated_log_partition_paths(tmp_path, "alerts")]
    assert got == ["alerts.jsonl", "alerts-2026-06-28.jsonl", "alerts-2026-06-30.jsonl"]


def test_partition_paths_empty(tmp_path: Path):
    assert dated_log_partition_paths(tmp_path / "nope", "alerts") == []


# ----------------------------------------------------------------------------- kst_partition_date
def test_kst_date_from_utc():
    # 2026-06-29T01:00:00+00:00 UTC = 10:00 KST 같은 날.
    assert kst_partition_date("2026-06-29T01:00:00+00:00") == "2026-06-29"


def test_kst_date_crosses_midnight():
    # 2026-06-29T15:30:00+00:00 UTC = 2026-06-30 00:30 KST → 다음날 파티션.
    assert kst_partition_date("2026-06-29T15:30:00+00:00") == "2026-06-30"


@pytest.mark.parametrize("bad", ["not-a-ts", "2026-06-29T01:00:00", ""])  # naive(tz 없음)→None
def test_kst_date_unparseable_or_naive_none(bad):
    assert kst_partition_date(bad) is None


def test_dated_partition_path_routes_by_ts(tmp_path: Path):
    base = tmp_path / "alerts.jsonl"
    p = dated_partition_path(base, "2026-06-29T15:30:00+00:00")  # → KST 2026-06-30
    assert p == tmp_path / "alerts-2026-06-30.jsonl"


def test_dated_partition_path_fallback_legacy_on_bad_ts(tmp_path: Path):
    base = tmp_path / "alerts.jsonl"
    assert dated_partition_path(base, "bad") == tmp_path / "alerts.jsonl"  # 파싱 불가→legacy


# ----------------------------------------------------------------------------- append_dated_jsonl
def test_append_dated_stamps_and_routes(tmp_path: Path):
    base = tmp_path / "reconciliation_log.jsonl"
    append_dated_jsonl(base, {"outcome": "orphan", "at_utc": "2026-06-29T02:00:00+00:00"})
    # 기존 at_utc 의 KST 날짜로 라우팅(2026-06-29 11:00 KST).
    target = tmp_path / "reconciliation_log-2026-06-29.jsonl"
    assert target.exists()
    rec = json.loads(target.read_text(encoding="utf-8").strip())
    assert rec["outcome"] == "orphan" and rec["at_utc"] == "2026-06-29T02:00:00+00:00"


def test_append_dated_adds_at_utc_when_missing(tmp_path: Path):
    base = tmp_path / "reconciliation_log.jsonl"
    append_dated_jsonl(base, {"outcome": "divergence"})  # at_utc 없음 → write 시점 stamp + 라우팅
    paths = dated_log_partition_paths(tmp_path, "reconciliation_log")
    assert len(paths) == 1
    rec = json.loads(paths[0].read_text(encoding="utf-8").strip())
    assert "at_utc" in rec and rec["outcome"] == "divergence"
