"""DASH-4: daily observation history accumulation + store round-trip."""
from __future__ import annotations

import json

import pytest

from stockbot.learning.measurement.observation_history import (
    ObservationHistoryError,
    ObservationHistoryStore,
    update_observation_day,
)
from stockbot.shared.contracts.dashboard_state import WatchlistView

_DATE = "2026-06-11"


def _w(
    symbol: str, *, decision: str, unmet=(), blocks=(), price: float | None = None,
    entry_meta: dict[str, object] | None = None,
    intent_demoted_by: str | None = None,
) -> WatchlistView:
    return WatchlistView(
        symbol=symbol, state="x", score=0.0, decision=decision,
        missing_confirmations=tuple(unmet), hard_blocks=tuple(blocks),
        sl=None, tp1=None, rr=None, spread_pct=None, data_age_sec=None,
        current_price=price, support=None, target_price=None,
        entry_meta=entry_meta,
        intent_demoted_by=intent_demoted_by,
    )


def test_first_pass_creates_records():
    out = update_observation_day(
        {}, [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=100.0)],
        trading_date=_DATE, now_utc="t0",
    )
    rec = out["A"]
    assert rec.passes == 1 and rec.trading_date == _DATE
    assert rec.first_seen_utc == "t0" and rec.last_seen_utc == "t0"
    assert rec.ever_ready is False
    assert rec.reason_counts == {"kospi_trend_ok": 1}
    assert rec.last_price == rec.low_price == rec.high_price == 100.0


def test_repeated_pass_accumulates_and_widens_range():
    out = update_observation_day(
        {}, [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=100.0)],
        trading_date=_DATE, now_utc="t0",
    )
    out = update_observation_day(
        out, [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok", "rvol_confirm"), price=105.0)],
        trading_date=_DATE, now_utc="t1",
    )
    rec = out["A"]
    assert rec.passes == 2
    assert rec.last_seen_utc == "t1" and rec.first_seen_utc == "t0"
    assert rec.reason_counts == {"kospi_trend_ok": 2, "rvol_confirm": 1}
    assert rec.low_price == 100.0 and rec.high_price == 105.0
    assert rec.last_price == 105.0


def test_ever_ready_latches_true():
    out = update_observation_day({}, [_w("A", decision="OBSERVING")], trading_date=_DATE, now_utc="t0")
    out = update_observation_day(out, [_w("A", decision="READY_ENTER")], trading_date=_DATE, now_utc="t1")
    out = update_observation_day(out, [_w("A", decision="BLOCKED", blocks=("kill_switch_active",))],
                                 trading_date=_DATE, now_utc="t2")
    rec = out["A"]
    assert rec.ever_ready is True               # latched even though the latest pass is BLOCKED
    assert rec.last_decision == "BLOCKED"
    assert rec.reason_counts.get("kill_switch_active") == 1


def test_symbol_absent_from_pass_keeps_prior():
    out = update_observation_day({}, [_w("A", decision="OBSERVING"), _w("B", decision="READY_ENTER")],
                                 trading_date=_DATE, now_utc="t0")
    out = update_observation_day(out, [_w("A", decision="WATCH:immediate")], trading_date=_DATE, now_utc="t1")
    assert out["A"].passes == 2 and out["A"].last_decision == "WATCH:immediate"
    assert out["B"].passes == 1 and out["B"].ever_ready is True  # untouched this pass


def test_store_roundtrip(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    day = update_observation_day(
        {}, [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=100.0),
             _w("B", decision="READY_ENTER", price=200.0)],
        trading_date=_DATE, now_utc="t0",
    )
    store.save(_DATE, day)
    loaded = store.load(_DATE)
    assert set(loaded) == {"A", "B"}
    assert loaded["A"].reason_counts == {"kospi_trend_ok": 1}
    assert loaded["B"].ever_ready is True and loaded["B"].last_price == 200.0
    # absent day -> empty (fresh), never an error
    assert store.load("2099-01-01") == {}


def test_loose_entry_meta_persists_in_existing_observation_record(tmp_path):
    meta = {
        "loose_entry": {"loose": True, "tranche_fraction": 1.0 / 3.0, "reason": "loose_immediate"}
    }
    store = ObservationHistoryStore(tmp_path)
    day = update_observation_day(
        {}, [_w(
            "A", decision="WATCH:queue", price=100.0, entry_meta=meta,
            intent_demoted_by="conviction",
        )],
        trading_date=_DATE, now_utc="t0",
    )
    store.save(_DATE, day)
    loaded = store.load(_DATE)["A"]
    assert loaded.last_entry_meta == meta
    assert loaded.last_intent_demoted_by == "conviction"


def test_intent_demote_counts_accumulate_by_reason():
    day = update_observation_day(
        {}, [_w("A", decision="WATCH:queue", intent_demoted_by="conviction")],
        trading_date=_DATE, now_utc="t0",
    )
    day = update_observation_day(
        day, [_w("A", decision="WATCH:queue", intent_demoted_by="retest_pending")],
        trading_date=_DATE, now_utc="t1",
    )
    day = update_observation_day(
        day, [_w("A", decision="READY_ENTER")],
        trading_date=_DATE, now_utc="t2",
    )
    assert day["A"].intent_demote_counts == {"conviction": 1, "retest_pending": 1}
    assert day["A"].last_intent_demoted_by is None


def test_old_record_without_intent_demote_fields_loads_honestly(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    p = store.path_for(_DATE)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(
        '{"version":1,"trading_date":"2026-06-11","records":{"A":{'
        '"symbol":"A","trading_date":"2026-06-11","passes":1,'
        '"first_seen_utc":"t0","last_seen_utc":"t0","last_decision":"OBSERVING",'
        '"ever_ready":false,"last_unmet":[],"last_blocks":[],"reason_counts":{},'
        '"last_price":null,"low_price":null,"high_price":null}}}',
        encoding="utf-8",
    )
    loaded = store.load(_DATE)["A"]
    assert loaded.last_intent_demoted_by is None
    assert loaded.intent_demote_counts == {}


def test_corrupt_intent_demote_fields_do_not_downgrade_to_absent(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    day = update_observation_day(
        {}, [_w("A", decision="WATCH:queue", intent_demoted_by="conviction")],
        trading_date=_DATE, now_utc="t0",
    )
    store.save(_DATE, day)
    p = store.path_for(_DATE)
    payload = json.loads(p.read_text(encoding="utf-8"))
    payload["records"]["A"]["last_intent_demoted_by"] = 7
    p.write_text(json.dumps(payload), encoding="utf-8")
    with pytest.raises(ObservationHistoryError, match="last_intent_demoted_by"):
        store.load(_DATE)


def test_corrupt_day_file_raises(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    p = store.path_for(_DATE)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("{ not valid json", encoding="utf-8")
    with pytest.raises(ObservationHistoryError):
        store.load(_DATE)
