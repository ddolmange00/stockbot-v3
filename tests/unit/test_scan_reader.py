"""dashboard/scan_reader.py — 스캐너 상태 + 오늘의 후보 read-only 집계.

검증: freshness 임계·signal_votes noise 필터·shape_candidate 필드선별·type_distribution·
최신 스캔 선택(created_at_utc)·honest-offline·sample_/구스키마 무시. shared/ 미접촉(tmp_path).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from dashboard.scan_reader import (
    ScanReader,
    _age_minutes,
    _signal_votes,
    freshness,
    shape_candidate,
    type_distribution,
)

NOW = datetime(2026, 6, 8, 0, 0, 0, tzinfo=UTC)


def _candidate(symbol, rank, score, types, votes):
    return {
        "symbol": symbol, "rank": rank, "context_score": score,
        "intraday_potential_score": score, "swing_context_score": score,
        "candidate_types": types, "engine_family_scores": {}, "allowed_playbooks": [],
        "key_levels": {"prior_high": 2250.0, "prior_low": 2170.0},
        "activation_required": ["spread_ok", "rvol_confirm"], "risk_flags": [],
        "engine_votes": votes,
    }


def _scan_file(tmp_path, market, mode, date, created_iso, candidates):
    doc = {
        "schema_version": "candidate.v1", "trading_date": date, "market": market,
        "scan_mode": mode, "created_at_utc": created_iso,
        "expires_at": "2026-06-08T07:00:00+00:00",
        "data_quality": {"status": "OK", "provider": "krx", "stale_symbols": []},
        "candidates": candidates,
        "provenance": {"run_id": "r1", "generator": "scan", "git_sha": "abc1234", "host": "h"},
    }
    p = tmp_path / f"{market}_{mode}_{date}.json"
    p.write_text(json.dumps(doc), encoding="utf-8")
    return p


# --------------------------------------------------------------------------- #
# 순수 헬퍼
# --------------------------------------------------------------------------- #
def test_freshness_thresholds():
    assert freshness(0) == "fresh"
    assert freshness(26 * 60) == "fresh"
    assert freshness(26 * 60 + 1) == "recent"
    assert freshness(90 * 60) == "recent"
    assert freshness(90 * 60 + 1) == "stale"
    assert freshness(None) == "unknown"


def test_signal_votes_strips_noise():
    votes = [
        "LIQUIDITY_ASSESSED", "CLOSE_WEAK", "VOLUME_MONEY_SURGE_DETECTED",
        "NOT_IMPLEMENTED:event_engine", "VCP_EVALUATED_FALSE", "OVERSOLD_REVERSAL_EVALUATED_FALSE",
    ]
    assert _signal_votes(votes) == ["LIQUIDITY_ASSESSED", "CLOSE_WEAK", "VOLUME_MONEY_SURGE_DETECTED"]
    assert _signal_votes(None) == []


def test_age_minutes_injected_now():
    assert _age_minutes("2026-06-07T23:00:00+00:00", NOW) == 60.0
    assert _age_minutes("bad", NOW) is None


def test_shape_candidate_selects_fields():
    c = _candidate("005930", 1, 91.28, ["INTRADAY_ORB", "SWING_BREAKOUT"],
                   ["CLOSE_WEAK", "VCP_EVALUATED_FALSE"])
    r = shape_candidate(c)
    assert r["symbol"] == "005930" and r["rank"] == 1 and r["context_score"] == 91.28
    assert r["candidate_types"] == ["INTRADAY_ORB", "SWING_BREAKOUT"]
    assert r["signal_votes"] == ["CLOSE_WEAK"]              # noise 제거
    assert r["key_levels"] == {"prior_high": 2250.0, "prior_low": 2170.0}


def test_shape_candidate_sanitizes_nan_and_nonstring():
    # malformed: rank=NaN, score=inf, types/리스트에 비-str → JSON-safe로 정화(/api/scan 크래시 방지).
    c = {"rank": float("nan"), "symbol": 5930, "context_score": float("inf"),
         "candidate_types": ["A", 7], "engine_votes": ["CLOSE_STRONG", 9],
         "key_levels": {"prior_high": float("nan")}, "risk_flags": "notalist"}
    r = shape_candidate(c)
    assert r["rank"] is None and r["symbol"] == "5930"
    assert r["context_score"] is None
    assert r["candidate_types"] == ["A", "7"]   # 전부 str
    assert r["signal_votes"] == ["CLOSE_STRONG"]  # 비-str 무시
    assert r["key_levels"] == {"prior_high": None}
    assert r["risk_flags"] == []                  # 비-list → []


def test_type_distribution_tolerates_non_dict():
    assert type_distribution([None, "x", {"candidate_types": "notalist"}, {"candidate_types": ["A"]}]) == [
        {"type": "A", "count": 1}]


def test_state_naive_now_no_crash(tmp_path):
    import datetime as _dt
    _scan_file(tmp_path, "KR", "PREMARKET", "2026-06-07", "2026-06-07T23:31:00+00:00",
               [_candidate("A", 1, 70.0, ["INTRADAY_ORB"], [])])
    # naive now 주입 → TypeError 없이 정상.
    s = ScanReader(tmp_path).state(now=_dt.datetime(2026, 6, 8, 0, 0, 0))
    assert s["data_status"]["scan"] == "live" and s["status"]["age_minutes"] is not None


def test_type_distribution_counts_and_sorts():
    cands = [
        {"candidate_types": ["A", "B"]},
        {"candidate_types": ["A"]},
        {"candidate_types": ["A", "C"]},
    ]
    dist = type_distribution(cands)
    assert dist[0] == {"type": "A", "count": 3}
    assert {d["type"] for d in dist} == {"A", "B", "C"}


# --------------------------------------------------------------------------- #
# ScanReader.state
# --------------------------------------------------------------------------- #
def test_state_picks_latest_by_created_at(tmp_path):
    _scan_file(tmp_path, "KR", "PREMARKET", "2026-06-07", "2026-06-07T23:31:00+00:00",
               [_candidate("OLD", 1, 50.0, ["SWING_BREAKOUT"], ["CLOSE_STRONG"])])
    _scan_file(tmp_path, "KR", "INTRADAY", "2026-06-07", "2026-06-07T05:49:00+00:00",
               [_candidate("MID", 1, 60.0, ["INTRADAY_ORB"], ["RANGE_EXPANSION"])])
    s = ScanReader(tmp_path).state(now=NOW)
    assert s["data_status"]["scan"] == "live"
    assert s["status"]["last_scan_mode"] == "PREMARKET"     # 23:31 > 05:49
    assert s["status"]["candidate_count"] == 1
    assert s["status"]["top_score"] == 50.0
    assert s["status"]["freshness"] == "fresh"              # 29분 전
    assert s["candidates"][0]["symbol"] == "OLD"
    assert len(s["recent_scans"]) == 2


def test_state_offline_when_empty(tmp_path):
    s = ScanReader(tmp_path).state(now=NOW)
    assert s["data_status"]["scan"] == "offline"
    assert s["status"]["candidate_count"] == 0 and s["status"]["freshness"] == "unknown"
    assert s["candidates"] == [] and s["recent_scans"] == []


def test_state_ignores_sample_and_wrong_schema(tmp_path):
    # sample_ 파일은 무시.
    (tmp_path / "sample_KR_PREMARKET_2026-06-05.json").write_text(
        json.dumps({"schema_version": "candidate.v1", "created_at_utc": "2026-06-07T23:59:00+00:00",
                    "candidates": []}), encoding="utf-8")
    # 구스키마도 무시.
    (tmp_path / "KR_PREMARKET_2026-06-06.json").write_text(
        json.dumps({"schema_version": "candidate.v0", "candidates": []}), encoding="utf-8")
    # 유효 1개.
    _scan_file(tmp_path, "KR", "PREMARKET", "2026-06-07", "2026-06-07T23:31:00+00:00",
               [_candidate("X", 1, 70.0, ["INTRADAY_ORB"], [])])
    s = ScanReader(tmp_path).state(now=NOW)
    assert s["status"]["candidate_count"] == 1 and s["candidates"][0]["symbol"] == "X"


def test_state_corrupt_file_skipped_not_raised(tmp_path):
    (tmp_path / "KR_PREMARKET_2026-06-07.json").write_text("{not json", encoding="utf-8")
    s = ScanReader(tmp_path).state(now=NOW)  # 절대 raise 안 함
    assert s["data_status"]["scan"] == "offline"


def test_market_filter(tmp_path):
    _scan_file(tmp_path, "US", "PREMARKET", "2026-06-07", "2026-06-07T23:31:00+00:00",
               [_candidate("AAPL", 1, 80.0, ["SWING_BREAKOUT"], [])])
    # KR 리더는 US 파일을 안 봄.
    assert ScanReader(tmp_path, market="KR").state(now=NOW)["data_status"]["scan"] == "offline"
    assert ScanReader(tmp_path, market="US").state(now=NOW)["status"]["candidate_count"] == 1
