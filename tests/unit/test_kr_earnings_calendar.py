"""KR-EC 국장 실적 캘린더 — 패턴 역산(L3)/법정기한(L4) 분기표·캐시 계약·임박 게이트(원칙 H)."""
from __future__ import annotations

import json
from datetime import date, datetime

from stockbot.markets.kr.sources.kr_earnings_calendar import (
    KR_EARNINGS_CALENDAR_FILENAME,
    estimate_next_earnings,
    load_kr_earnings_soon,
    refresh_kr_earnings_calendar,
    symbols_from_latest_candidates,
)

_NOW = datetime.fromisoformat("2026-07-19T09:00:00+09:00")


# --------------------------------------------------------------------------- #
# estimate_next_earnings — 분기표
# --------------------------------------------------------------------------- #

def test_pattern_median_offset_quarterly():
    # 과거 분기 공시 = 분기말 + 40/42/44일 → 중앙값 42. 대상 = 2026-06-30(2Q — 미공시 상태).
    past = [date(2025, 8, 11), date(2025, 11, 11), date(2026, 5, 14)]  # off 42·42·44
    out = estimate_next_earnings(past, date(2026, 7, 19))
    assert out["basis"] == "pattern" and out["estimated"] is True
    assert out["date"] == "2026-08-11"  # 2026-06-30 + 42
    assert out["deadline"] == "2026-08-14"  # +45 법정기한
    assert out["n_samples"] == 3


def test_pattern_clamped_to_statutory_deadline():
    # 중앙값 오프셋이 기한 초과(과거 지연 패턴) → 기한으로 클램프(기한 후 발표 prior = 부정직).
    past = [date(2025, 8, 20), date(2025, 11, 19)]  # off 51·50 → median 51 > 45
    out = estimate_next_earnings(past, date(2026, 7, 19))
    assert out["basis"] == "pattern"
    assert out["date"] == out["deadline"] == "2026-08-14"


def test_statutory_fallback_when_samples_short():
    out = estimate_next_earnings([date(2026, 5, 14)], date(2026, 7, 19))  # 표본 1 < 2
    assert out["basis"] == "statutory"
    assert out["date"] == "2026-08-14" and out["n_samples"] == 1


def test_annual_bucket_separated_from_quarterly():
    # 대상 = 2026-12-31(연차) 가정: today 2027-01-15·4Q 미공시. 분기 표본은 버킷 제외 →
    # 연차 표본 2개(3/15·3/20 → off 74·79)만으로 중앙값 79.
    past = [date(2025, 3, 15), date(2026, 3, 20), date(2026, 5, 14), date(2026, 8, 12)]
    out = estimate_next_earnings(past, date(2027, 1, 15))
    assert out["basis"] == "pattern" and out["n_samples"] == 2
    assert out["date"] == "2027-03-20"  # 2026-12-31 + 79
    assert out["deadline"] == "2027-03-31"  # +90


def test_target_advances_when_quarter_already_reported():
    # 2Q(6-30) 공시가 이미 관측(7-10) → 대상 = 3Q(9-30). 오프셋 중앙값 10 → 10-10.
    past = [date(2026, 4, 10), date(2026, 7, 10)]
    out = estimate_next_earnings(past, date(2026, 7, 19))
    assert out["date"] == "2026-10-10" and out["deadline"] == "2026-11-14"


# --------------------------------------------------------------------------- #
# refresh — 캐시 계약(fail-soft·same-day 0콜)
# --------------------------------------------------------------------------- #

class _Rec:
    def __init__(self, rcept_dt, report_nm):
        self.rcept_dt, self.report_nm = rcept_dt, report_nm


def _gb(url, params):  # corpCode ZIP 대체 — fetch_corp_code_map 을 우회하기 위해 monkeypatch 로 대체
    raise AssertionError("get_bytes 는 monkeypatch 경로에서만")


def test_refresh_writes_cache_and_same_day_is_zero_fetch(tmp_path, monkeypatch):
    import stockbot.markets.kr.sources.kr_earnings_calendar as m

    monkeypatch.setattr(m, "fetch_corp_code_map", lambda gb, key: {"005930": "00126380"})
    calls = {"n": 0}

    def _fetch_list(gj, key, corp, bgn, end):
        calls["n"] += 1
        return [_Rec("20260514", "분기보고서 (2026.03)"), _Rec("20251111", "분기보고서"),
                _Rec("20250811", "반기보고서"), _Rec("20260102", "기업설명회(IR)개최")]  # IR = 비실적 제외

    monkeypatch.setattr(m, "fetch_disclosure_list", _fetch_list)
    out = refresh_kr_earnings_calendar("KEY", ["005930"], tmp_path, now=_NOW, get_bytes=_gb)
    assert out is not None and out["kst_date"] == "2026-07-19"
    row = out["rows"][0]
    assert row["symbol"] == "005930" and row["estimated"] is True
    assert (tmp_path / KR_EARNINGS_CALENDAR_FILENAME).exists()
    assert calls["n"] == 1
    # same-day 재호출 = fetch 0(캐시 직독).
    out2 = refresh_kr_earnings_calendar("KEY", ["005930"], tmp_path, now=_NOW, get_bytes=_gb)
    assert calls["n"] == 1 and out2["kst_date"] == "2026-07-19"


def test_refresh_keeps_old_cache_on_failure_and_missing_key(tmp_path, monkeypatch):
    import stockbot.markets.kr.sources.kr_earnings_calendar as m

    old = {"kst_date": "2026-07-18", "rows": [{"symbol": "005930", "date": "2026-08-11",
                                               "basis": "pattern", "estimated": True}]}
    (tmp_path / KR_EARNINGS_CALENDAR_FILENAME).write_text(json.dumps(old), encoding="utf-8")
    # 키 부재 = 구 캐시 유지.
    assert refresh_kr_earnings_calendar(None, ["005930"], tmp_path, now=_NOW)["kst_date"] == "2026-07-18"
    # corpCode 실패 = 구 캐시 유지(fail-soft).
    def _boom(gb, key):
        raise RuntimeError("dart down")
    monkeypatch.setattr(m, "fetch_corp_code_map", _boom)
    out = refresh_kr_earnings_calendar("KEY", ["005930"], tmp_path, now=_NOW, get_bytes=_gb)
    assert out["kst_date"] == "2026-07-18"


# --------------------------------------------------------------------------- #
# load_kr_earnings_soon — 임박 게이트(pattern 만·오늘/내일·inert 폴백)
# --------------------------------------------------------------------------- #

def _write_cal(tmp_path, rows):
    (tmp_path / KR_EARNINGS_CALENDAR_FILENAME).write_text(
        json.dumps({"kst_date": "2026-07-19", "rows": rows}), encoding="utf-8")


def test_earnings_soon_fires_only_for_pattern_basis_in_window(tmp_path):
    _write_cal(tmp_path, [
        {"symbol": "005930", "date": "2026-07-20", "basis": "pattern"},   # 내일 = 발화
        {"symbol": "000660", "date": "2026-07-20", "basis": "statutory"},  # 마감일 폭 = 미발화(정직)
        {"symbol": "035720", "date": "2026-07-25", "basis": "pattern"},   # 창 밖
    ])
    assert load_kr_earnings_soon(tmp_path, "005930", now=_NOW) is True
    assert load_kr_earnings_soon(tmp_path, "000660", now=_NOW) is False
    assert load_kr_earnings_soon(tmp_path, "035720", now=_NOW) is False
    assert load_kr_earnings_soon(tmp_path, "미등재", now=_NOW) is False


def test_earnings_soon_absent_cache_is_inert(tmp_path):
    assert load_kr_earnings_soon(tmp_path, "005930", now=_NOW) is False


# --------------------------------------------------------------------------- #
# symbols_from_latest_candidates
# --------------------------------------------------------------------------- #

def test_symbols_from_latest_candidates_dedup_and_cap(tmp_path):
    (tmp_path / "KR_PREMARKET_2026-07-16.json").write_text(json.dumps(
        {"candidates": [{"symbol": "OLD"}]}), encoding="utf-8")
    (tmp_path / "KR_PREMARKET_2026-07-17.json").write_text(json.dumps(
        {"candidates": [{"symbol": "005930"}, {"symbol": "000660"}, {"symbol": "005930"}]}),
        encoding="utf-8")
    assert symbols_from_latest_candidates(tmp_path) == ["005930", "000660"]  # 최신 파일·dedup
    assert symbols_from_latest_candidates(tmp_path / "없음") == []
