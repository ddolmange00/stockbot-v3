"""DASH-4b: dashboard observation history reader (read-only, offline-tolerant)."""
from __future__ import annotations

from stockbot.learning.measurement.observation_history import (
    ObservationHistoryStore,
    update_observation_day,
)
from stockbot.shared.contracts.dashboard_state import WatchlistView
from stockbot.surface.dashboard.observation_reader import ObservationReader

_DATE = "2026-06-11"


def _w(symbol, *, decision, unmet=(), blocks=(), price=None):
    return WatchlistView(
        symbol=symbol, state="x", score=0.0, decision=decision,
        missing_confirmations=tuple(unmet), hard_blocks=tuple(blocks),
        sl=None, tp1=None, rr=None, spread_pct=None, data_age_sec=None,
        current_price=price, support=None, target_price=None,
    )


def _seed(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    day = update_observation_day(
        {},
        [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=100.0),
         _w("B", decision="READY_ENTER", price=200.0)],
        trading_date=_DATE, now_utc="t0",
    )
    day = update_observation_day(
        day, [_w("A", decision="OBSERVING", unmet=("kospi_trend_ok",), price=98.0)],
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
    # B: reached READY -> honest "준비도달(관찰모드)" (observe never enters).
    assert rows["B"]["ever_ready"] is True
    assert rows["B"]["reason"] == "준비도달(관찰모드)"
    assert _DATE in r["available_dates"]


def test_not_ready_sorted_first(tmp_path):
    _seed(tmp_path)
    rows = ObservationReader(tmp_path).state(_DATE)["rows"]
    # not-yet-ready (A) is what needs attention -> sorted before the ready one (B).
    assert rows[0]["symbol"] == "A" and rows[-1]["symbol"] == "B"


def test_name_resolver_attaches_korean_name(tmp_path):
    # surface 패널과 동일하게 코드→한글명 부착. 미해결/부재는 코드 그대로(fail-soft).
    _seed(tmp_path)

    class _Names:
        def name_map(self, symbols):
            return {"A": "에이종목"}  # B intentionally unresolved -> falls back to code

    rows = {r["symbol"]: r for r in ObservationReader(tmp_path, name_resolver=_Names()).state(_DATE)["rows"]}
    assert rows["A"]["name"] == "에이종목"
    assert rows["B"]["name"] == "B"  # unresolved -> code fallback


def test_no_name_resolver_omits_name_field(tmp_path):
    _seed(tmp_path)
    rows = ObservationReader(tmp_path).state(_DATE)["rows"]
    assert all("name" not in r for r in rows)  # 부재 시 name 미부착(테스트=네트워크 회피)


def test_corrupt_file_yields_empty(tmp_path):
    store = ObservationHistoryStore(tmp_path)
    p = store.path_for(_DATE)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("{ broken", encoding="utf-8")
    # the dashboard view must not crash on a corrupt file — empty, honest.
    r = ObservationReader(tmp_path).state(_DATE)
    assert r["rows"] == []
