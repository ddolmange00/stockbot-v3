"""DASH-4: daily observation history accumulation + store round-trip."""
from __future__ import annotations

import pytest

from common.contracts.dashboard_state import WatchlistView
from v3_trader.runtime.observation_history import (
    ObservationHistoryError,
    ObservationHistoryStore,
    update_observation_day,
)

_DATE = "2026-06-11"


def _w(
    symbol: str, *, decision: str, unmet=(), blocks=(), price: float | None = None,
    candidate_state: str | None = None,
) -> WatchlistView:
    return WatchlistView(
        symbol=symbol, state="x", score=0.0, decision=decision,
        missing_confirmations=tuple(unmet), hard_blocks=tuple(blocks),
        sl=None, tp1=None, rr=None, spread_pct=None, data_age_sec=None,
        current_price=price, support=None, target_price=None,
        candidate_state=candidate_state,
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


def test_candidate_state_accumulates_and_entry_eligible_latches():
    out = update_observation_day(
        {}, [_w("A", decision="OBSERVING", candidate_state="WATCHING")],
        trading_date=_DATE, now_utc="t0",
    )
    out = update_observation_day(
        out, [_w("A", decision="READY_ENTER", candidate_state="ENTRY_ELIGIBLE")],
        trading_date=_DATE, now_utc="t1",
    )
    out = update_observation_day(
        out, [_w("A", decision="BLOCKED", blocks=("kill_switch_active",), candidate_state="BLOCKED")],
        trading_date=_DATE, now_utc="t2",
    )
    rec = out["A"]
    assert rec.last_candidate_state == "BLOCKED"
    assert rec.ever_entry_eligible is True
    assert rec.state_counts == {"WATCHING": 1, "ENTRY_ELIGIBLE": 1, "BLOCKED": 1}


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
    assert loaded["B"].ever_entry_eligible is False  # old rows without candidate_state stay honest
    # absent day -> empty (fresh), never an error
    assert store.load("2099-01-01") == {}


def test_store_roundtrip_preserves_candidate_state(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    day = update_observation_day(
        {}, [_w("A", decision="READY_ENTER", candidate_state="ENTRY_ELIGIBLE")],
        trading_date=_DATE, now_utc="t0",
    )
    store.save(_DATE, day)
    loaded = store.load(_DATE)["A"]
    assert loaded.last_candidate_state == "ENTRY_ELIGIBLE"
    assert loaded.ever_entry_eligible is True
    assert loaded.state_counts == {"ENTRY_ELIGIBLE": 1}


def test_corrupt_day_file_raises(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    p = store.path_for(_DATE)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("{ not valid json", encoding="utf-8")
    with pytest.raises(ObservationHistoryError):
        store.load(_DATE)
