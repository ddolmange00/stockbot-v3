"""The deep-analysis refresh population: current sources, retired-path records first, honest order.

2026-10-04 audit: 645 of 684 stored KR analyses were the retired producer's (consensus / investor
flow / credit balance / short flow "provider not configured"), and the KR batch saw only the
watchlist because the legacy candidate files stopped on 09-25.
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
    runner_symbols,
    stored_states,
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


def _runtime(tmp_path: Path) -> tuple[Path, Path]:
    state = tmp_path / "runner"
    state.mkdir()
    conn = sqlite3.connect(state / "runtime.sqlite")
    # The columns the reader selects, named and typed as runtime.sqlite v10 has them.
    conn.executescript("""
        CREATE TABLE candidate_record (candidate_id TEXT NOT NULL PRIMARY KEY, instrument_id TEXT NOT NULL,
          state TEXT NOT NULL, created_at_ns INTEGER NOT NULL, terminal_reason TEXT, ended_at_ns INTEGER) STRICT;
        CREATE TABLE position_state (position_id TEXT NOT NULL PRIMARY KEY, instrument_id TEXT NOT NULL,
          updated_at_ns INTEGER NOT NULL, state_json TEXT NOT NULL) STRICT;
    """)
    conn.executemany("INSERT INTO candidate_record VALUES (?,?,?,?,?,?)", [
        ("c1", "i-obs", "OBSERVING", 300, None, None),
        ("c2", "i-ready-old", "SCENARIO_READY", 100, None, None),
        ("c3", "i-ready-new", "SCENARIO_READY", 200, None, None),
        ("c4", "i-closed", "CLOSED", 400, "HORIZON_EXPIRED", 500),
        ("c5", "i-us", "SCENARIO_READY", 600, None, None),
    ])
    conn.executemany("INSERT INTO position_state VALUES (?,?,?,?)", [
        ("p1", "i-held", 10, json.dumps({"instrument_id": "i-held", "phase": "OPEN"})),
        ("p2", "i-flat", 20, json.dumps({"instrument_id": "i-flat", "phase": "CLOSED"})),
    ])
    conn.commit()
    conn.close()
    config = tmp_path / "shadow_config.json"
    config.write_text(json.dumps({"schema": "shadow_config.v1", "instruments": [
        {"instrument_id": iid, "venue_symbol": {"market": market, "symbol": symbol}}
        for iid, market, symbol in (
            ("i-obs", "KR", "000300"), ("i-ready-old", "KR", "000200"), ("i-ready-new", "KR", "000210"),
            ("i-closed", "KR", "000400"), ("i-us", "US", "AAPL"), ("i-held", "KR", "000100"),
            ("i-flat", "KR", "000110"),
        )
    ]}), encoding="utf-8")
    return state, config


def test_runner_holdings_and_live_candidates_come_from_runtime_sqlite_read_only(tmp_path) -> None:
    state, config = _runtime(tmp_path)
    before = (state / "runtime.sqlite").read_bytes()
    held, live, notes = runner_symbols([(state, (config,))], "KR")
    assert held == ["000100"]                                   # CLOSED position is not a holding
    assert live == ["000210", "000200", "000300"]               # SCENARIO_READY newest first, then the rest
    assert notes == []
    assert (state / "runtime.sqlite").read_bytes() == before
    assert not (state / "runtime.sqlite-wal").exists()
    _held, us_live, _ = runner_symbols([(state, (config,))], "US")
    assert us_live == ["AAPL"]


def test_an_unopened_runner_is_a_note_not_an_empty_success(tmp_path) -> None:
    held, live, notes = runner_symbols([(tmp_path / "nowhere", (tmp_path / "missing.json",))], "KR")
    assert (held, live) == ([], [])
    assert any("없음" in note for note in notes)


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
