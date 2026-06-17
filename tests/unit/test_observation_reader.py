"""DASH-4b: dashboard observation history reader (read-only, offline-tolerant)."""
from __future__ import annotations

from common.contracts.dashboard_state import WatchlistView
from dashboard.observation_reader import ObservationReader
from v3_trader.runtime.observation_history import (
    ObservationHistoryStore,
    update_observation_day,
)

_DATE = "2026-06-11"


def _w(symbol, *, decision, unmet=(), blocks=(), price=None, candidate_state=None):
    return WatchlistView(
        symbol=symbol, state="x", score=0.0, decision=decision,
        missing_confirmations=tuple(unmet), hard_blocks=tuple(blocks),
        sl=None, tp1=None, rr=None, spread_pct=None, data_age_sec=None,
        current_price=price, support=None, target_price=None,
        candidate_state=candidate_state,
    )


def _seed(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    day = update_observation_day(
        {},
        [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=100.0, candidate_state="WATCHING"),
         _w("B", decision="READY_ENTER", price=200.0, candidate_state="ENTRY_ELIGIBLE")],
        trading_date=_DATE, now_utc="t0",
    )
    day = update_observation_day(
        day, [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=98.0, candidate_state="WATCHING")],
        trading_date=_DATE, now_utc="t1",
    )
    store.save(_DATE, day)


def test_absent_day_is_empty_not_error(tmp_path):
    r = ObservationReader(tmp_path).state("2099-01-01")
    assert r["rows"] == [] and r["count"] == 0 and r["trading_date"] == "2099-01-01"


def test_reads_and_projects_no_entry_reason(tmp_path):
    _seed(tmp_path)
    r = ObservationReader(tmp_path).state(_DATE)
    rows = {row["symbol"]: row for row in r["rows"]}
    # A: never ready -> dominant blocking reason surfaced; observed twice; price range tracked.
    assert rows["A"]["ever_ready"] is False
    assert rows["A"]["reason"] == "kospi_trend_ok"
    assert rows["A"]["passes"] == 2
    assert rows["A"]["low_price"] == 98.0 and rows["A"]["high_price"] == 100.0
    assert rows["A"]["last_candidate_state"] == "WATCHING"
    assert rows["A"]["state_counts"] == {"WATCHING": 2}
    # B: reached READY -> honest "준비도달(관찰모드)" (observe never enters).
    assert rows["B"]["ever_ready"] is True
    assert rows["B"]["ever_entry_eligible"] is True
    assert rows["B"]["last_candidate_state"] == "ENTRY_ELIGIBLE"
    assert rows["B"]["reason"] == "준비도달(관찰모드)"
    assert r["state_counts"] == {"WATCHING": 2, "ENTRY_ELIGIBLE": 1}
    assert _DATE in r["available_dates"]


def test_not_ready_sorted_first(tmp_path):
    _seed(tmp_path)
    rows = ObservationReader(tmp_path).state(_DATE)["rows"]
    # not-yet-ready (A) is what needs attention -> sorted before the ready one (B).
    assert rows[0]["symbol"] == "A" and rows[-1]["symbol"] == "B"


def test_corrupt_file_yields_empty(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    p = store.path_for(_DATE)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("{ broken", encoding="utf-8")
    # the dashboard view must not crash on a corrupt file — empty, honest.
    r = ObservationReader(tmp_path).state(_DATE)
    assert r["rows"] == []
