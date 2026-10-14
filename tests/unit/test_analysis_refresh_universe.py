"""The deep-analysis refresh population: current sources, retired-path records first, honest order.

2026-10-04 audit: 645 of 684 stored KR analyses were the retired producer's (consensus / investor
flow / credit balance / short flow "provider not configured"), and the KR batch saw only the
watchlist because the legacy candidate files stopped on 09-25. The runner tiers (HOLDING,
RUNNER_CANDIDATE) are read by ``holding_events.read_runner_interest`` (tested in
``test_holding_events.py``; the batch's use of it in ``test_data_jobs.py``).
"""
from __future__ import annotations

import json
import sqlite3
from datetime import UTC, datetime, timedelta
from pathlib import Path

from stockbot.analysis.analysis_refresh_universe import (
    StoredState,
    desk_demand_symbols,
    refresh_plan,
    stored_states,
    stored_states_of,
    turnover_rank,
    us_common_symbols,
)

NOW = datetime(2026, 10, 5, 0, 0, tzinfo=UTC)


def _state(hours: float, *retired: str) -> StoredState:
    return StoredState(NOW - timedelta(hours=hours), tuple(retired))


def test_tiers_come_first_and_retired_path_records_lead_inside_a_tier() -> None:
    stored = {
        "A": _state(1),                       # watchlist, fresh
        "B": _state(30),                      # watchlist, stale
        "C": _state(400, "consensus"),        # coverage, retired path
        "D": _state(50),                      # coverage, inside the long limit
        "E": _state(200),                     # stored only, past the long limit
        "F": _state(10, "investor_flow"),     # stored only, retired path (fresh by age)
        "G": _state(60),                      # stored only, fresh by the long limit
    }
    plan = refresh_plan(
        {"HOLDING": ["H"], "WATCHLIST": ["A", "B"], "COVERAGE": ["D", "X", "C", "B"]},
        stored, now=NOW, max_age=timedelta(hours=20), long_max_age=timedelta(hours=120),
    )
    assert [(i.symbol, i.tier, i.reason) for i in plan.due] == [
        ("H", "HOLDING", "MISSING"),
        ("B", "WATCHLIST", "STALE"),
        ("C", "COVERAGE", "RETIRED_PATH"),     # retired first inside its tier
        ("X", "COVERAGE", "MISSING"),
        ("F", "STORED", "RETIRED_PATH"),
        ("E", "STORED", "STALE"),
    ]
    # B counted once (watchlist); STORED holds only what no other tier took (E, F, G); D and G are
    # fresh under the long limit.
    assert plan.seen == {"HOLDING": 1, "WATCHLIST": 2, "COVERAGE": 3, "STORED": 3}
    assert plan.fresh == {"WATCHLIST": 1, "COVERAGE": 1, "STORED": 1}


def test_a_section_stored_as_not_configured_marks_the_retired_path() -> None:
    retired = {
        "pit_cutoff": "2026-09-15T06:00:00+00:00",
        "evidence": {"sections": [
            {"section": "consensus", "blank_reason": "consensus provider not configured"},
            {"section": "news", "blank_reason": None},
        ]},
    }
    current = {"pit_cutoff": "2026-10-02T06:00:00+00:00",
               "evidence": {"sections": [{"section": "short", "blank_reason": "KRX MDC 계정 폐기 — 대체 정본 없음"}]}}
    states = stored_states([("000150", json.dumps(retired)), ("005930", json.dumps(current)), ("BAD", "{")])
    assert states["000150"].retired_sections == ("consensus",)
    assert states["005930"].retired_sections == ()
    assert "BAD" not in states  # unreadable = refreshed as missing, never trusted

    # The same states from the lake reader's rows (the documents never reach Python).
    rows = [
        {"symbol": "000150", "pit_cutoff": retired["pit_cutoff"], "sections": retired["evidence"]["sections"]},
        {"symbol": "005930", "pit_cutoff": current["pit_cutoff"], "sections": current["evidence"]["sections"]},
        {"symbol": "BAD", "pit_cutoff": "", "sections": None},
    ]
    assert stored_states_of(rows) == states


def test_desk_demand_is_the_owners_recent_requests_newest_first(tmp_path) -> None:
    import importlib.util

    spec = importlib.util.spec_from_file_location(
        "ar_job", Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs" / "analysis_requests.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    db = tmp_path / "analysis_requests.sqlite"
    conn = sqlite3.connect(db)
    conn.executescript(module.DDL)  # the desk server's own schema text
    at = lambda days: int((NOW - timedelta(days=days)).timestamp() * 1_000_000)  # noqa: E731
    conn.executemany(
        "INSERT INTO requests (request_id, market, symbol, state, requested_at_us) VALUES (?,?,?,?,?)",
        [("r1", "KR", "072950", "DONE", at(3)), ("r2", "KR", "000150", "DONE", at(1)),
         ("r3", "KR", "072950", "DONE", at(2)), ("r4", "KR", "005380", "DONE", at(40)),
         ("r5", "US", "INTC", "DONE", at(1))],
    )
    conn.commit()
    conn.close()
    assert desk_demand_symbols(db, "KR", now=NOW) == ["000150", "072950"]
    assert desk_demand_symbols(tmp_path / "absent.sqlite", "KR", now=NOW) == []


def test_turnover_rank_orders_by_mean_traded_value_and_keeps_thin_names_last() -> None:
    sessions = [f"202609{d:02d}" for d in range(1, 21)]
    lane = lambda close, volume, n=20: {  # noqa: E731
        "days": sessions[-n:], "close": [close] * n, "volume": [volume] * n,
    }
    bars = {"BIG": lane(100.0, 1_000_000), "MID": lane(50.0, 100_000), "THIN": lane(500.0, 9_000_000, n=5)}
    order, measured = turnover_rank(["THIN", "MID", "NONE", "BIG"], bars, sessions)
    assert order == ["BIG", "MID", "THIN", "NONE"] and measured == 2


def test_us_coverage_takes_common_stocks_only() -> None:
    master = {"symbols": [
        {"symbol": "AAPL", "name": "Apple Inc. - Common Stock"},
        {"symbol": "BAC$K", "name": "Bank of America Corporation Depositary Shares Series K"},
        {"symbol": "PFFA", "name": "Virtus InfraCap U.S. Preferred Stock Fund"},
        {"symbol": "TVC", "name": "Tennessee Valley Authority Power Bonds 2028"},
        {"symbol": "NVDA", "name": "NVIDIA Corporation - Common Stock"},
    ]}
    assert us_common_symbols(master) == ["AAPL", "NVDA"]
