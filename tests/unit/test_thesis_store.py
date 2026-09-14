"""W1 — durable watchlist thesis store (scanner-side, trade-inert).

Mirrors test_position_store.py: round-trip, cold-boot vs fail-loud, additive backward-compat.
All writes go to tmp_path (never shared/).
"""
from __future__ import annotations

import json

import pytest

from stockbot.scenario.thesis_store import (
    ThesisRecord,
    ThesisScorePoint,
    ThesisState,
    ThesisStoreError,
    WatchlistStore,
)

_UTC = "2026-06-03T23:30:00+00:00"   # 06-04 08:30 KST premarket (tz-aware)


def _point(trading_date="2026-06-04", rank=3, scan_mode="PREMARKET"):
    return ThesisScorePoint(
        trading_date=trading_date, observed_at_utc=_UTC, scan_mode=scan_mode,
        rank=rank, context_score=80.0, intraday_potential_score=70.0,
        engine_votes_summary=("PULLBACK", "SUPPORT_HOLD"),
    )


def _record(symbol="005930", dates=("2026-06-04",), state=ThesisState.WATCHING):
    return ThesisRecord(
        symbol=symbol, first_seen=dates[0], first_seen_at_utc=_UTC, last_seen=dates[-1],
        seen_trading_dates=tuple(dates), state=state, thesis_text="PULLBACK; support 70000; tracked",
        score_history=(_point(dates[-1]),), last_updated_utc=_UTC,
    )


# --------------------------- days_tracked (derived, idempotent) ---------------------------


def test_days_tracked_is_distinct_count():
    rec = _record(dates=("2026-06-04", "2026-06-05", "2026-06-08"))
    assert rec.days_tracked == 3


def test_days_tracked_dedups_repeated_dates():
    # 같은 날 PREMARKET+INTRADAY 두 번 들어와도 days_tracked는 1 (set 파생 = lost-update idempotent)
    rec = _record(dates=("2026-06-04", "2026-06-04", "2026-06-04"))
    assert rec.days_tracked == 1


# --------------------------- round-trip ---------------------------


def test_score_point_round_trip():
    p = _point()
    assert ThesisScorePoint.from_dict(p.to_dict()) == p


def test_score_point_scan_profile_round_trip_and_additive():
    p = ThesisScorePoint(
        trading_date="2026-06-04", observed_at_utc=_UTC, scan_mode="CLOSE", rank=1,
        context_score=80.0, intraday_potential_score=70.0, scan_profile="nxt_after",
    )
    assert ThesisScorePoint.from_dict(p.to_dict()).scan_profile == "nxt_after"
    # additive: an old score point dict without scan_profile loads with "" (falls back to scan_mode key)
    old = {"trading_date": "2026-06-04", "observed_at_utc": _UTC, "scan_mode": "CLOSE",
           "rank": 1, "context_score": 80.0, "intraday_potential_score": 70.0}
    assert ThesisScorePoint.from_dict(old).scan_profile == ""


def test_record_round_trip():
    rec = _record(dates=("2026-06-04", "2026-06-05"), state=ThesisState.READY)
    assert ThesisRecord.from_dict(rec.to_dict()) == rec


def test_store_save_load_round_trip(tmp_path):
    store = WatchlistStore(tmp_path)
    recs = {"005930": _record("005930"), "000660": _record("000660", state=ThesisState.READY)}
    store.save(recs)
    loaded = store.load()
    assert loaded == recs
    assert loaded["000660"].state is ThesisState.READY


# --------------------------- cold boot vs fail-loud ---------------------------


def test_cold_boot_absent_file_is_empty(tmp_path):
    assert WatchlistStore(tmp_path).load() == {}


def test_corrupt_json_fails_loud(tmp_path):
    store = WatchlistStore(tmp_path)
    store.path.write_text("{ not json", encoding="utf-8")
    with pytest.raises(ThesisStoreError):  # invalid JSON wrapped → fail-loud, never cold-boot
        store.load()


def test_wrong_version_fails_loud(tmp_path):
    store = WatchlistStore(tmp_path)
    store.path.write_text(json.dumps({"version": 999, "thesis": {}}), encoding="utf-8")
    with pytest.raises(ThesisStoreError):
        store.load()


def test_bad_encoding_fails_loud(tmp_path):
    # F 등록부 항목 '3': UnicodeDecodeError도 ThesisStoreError로 정규화(fail-loud 계약 타입 보존).
    store = WatchlistStore(tmp_path)
    store.path.write_bytes(b"\xff\xfe\x00not-utf8")
    with pytest.raises(ThesisStoreError):
        store.load()


def test_io_error_fails_loud(tmp_path):
    # F 등록부 항목 '3': 파일이 아닌 디렉터리(IsADirectoryError=OSError)면 조용히 cold-boot 하지 않고 fail-loud.
    store = WatchlistStore(tmp_path)
    store.path.mkdir()  # 경로가 디렉터리 → read 시 OSError
    with pytest.raises(ThesisStoreError):
        store.load()


def test_thesis_not_object_fails_loud(tmp_path):
    store = WatchlistStore(tmp_path)
    store.path.write_text(json.dumps({"version": 1, "thesis": []}), encoding="utf-8")
    with pytest.raises(ThesisStoreError):
        store.load()


def test_key_symbol_mismatch_is_corruption(tmp_path):
    store = WatchlistStore(tmp_path)
    store.save({"005930": _record("005930")})
    data = json.loads(store.path.read_text(encoding="utf-8"))
    data["thesis"]["WRONGKEY"] = data["thesis"].pop("005930")  # key != record.symbol
    store.path.write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ThesisStoreError):
        store.load()


def test_corrupt_record_fails_loud(tmp_path):
    store = WatchlistStore(tmp_path)
    store.save({"005930": _record("005930")})
    data = json.loads(store.path.read_text(encoding="utf-8"))
    data["thesis"]["005930"]["state"] = "BOGUS"  # unknown state
    store.path.write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ThesisStoreError):
        store.load()


# --------------------------- validation (fail-loud on construction) ---------------------------


def test_naive_first_seen_at_utc_rejected():
    with pytest.raises(ThesisStoreError):
        ThesisRecord(
            symbol="X", first_seen="2026-06-04", first_seen_at_utc="2026-06-04T08:30:00",  # naive
            last_seen="2026-06-04", seen_trading_dates=("2026-06-04",),
            state=ThesisState.WATCHING, thesis_text="t",
        )


def test_empty_seen_trading_dates_rejected():
    with pytest.raises(ThesisStoreError):
        ThesisRecord(
            symbol="X", first_seen="2026-06-04", first_seen_at_utc=_UTC,
            last_seen="2026-06-04", seen_trading_dates=(),  # empty
            state=ThesisState.WATCHING, thesis_text="t",
        )


def test_bad_trading_date_rejected():
    with pytest.raises(ThesisStoreError):
        _point(trading_date="garbage")


def test_empty_symbol_rejected():
    with pytest.raises(ThesisStoreError):
        _record(symbol="")


# --------------------------- additive backward-compat ---------------------------


def test_old_file_missing_optional_fields_loads(tmp_path):
    # 미래 v1 파일이 옵션 필드(score_history·last_updated_utc·engine_votes_summary) 부재여도 graceful
    store = WatchlistStore(tmp_path)
    minimal = {
        "version": 1,
        "thesis": {
            "005930": {
                "symbol": "005930", "first_seen": "2026-06-04", "first_seen_at_utc": _UTC,
                "last_seen": "2026-06-04", "seen_trading_dates": ["2026-06-04"],
                "state": "WATCHING", "thesis_text": "t",
                # score_history / last_updated_utc 의도적 부재
            }
        },
    }
    store.path.write_text(json.dumps(minimal), encoding="utf-8")
    rec = store.load()["005930"]
    assert rec.score_history == ()
    assert rec.last_updated_utc == ""
    assert rec.days_tracked == 1
