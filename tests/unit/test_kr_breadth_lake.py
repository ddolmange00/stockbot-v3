"""KR market breadth over the lake (CLEAN-5) — the JSON-ledger path's Python outputs are the golden.

``rust/stock-data/tests/fixtures/kr_breadth_parity.json`` holds ``build_breadth_from_cache`` run on a real
``MarketOhlcvCache`` of per-date files (``gen_kr_breadth_parity.py``, FROZEN). The same bars and memberships
go into a temporary lake here; the lake path must give the same numbers:

* ``stockcore.bars_kr_breadth`` (Rust: lake D1 → views → board internals, KR-wide snapshot, HHI) equals the
  recorded output field for field (``build``); with a 2:1 split (``build_split``) the stated difference only;
* ``stockbot_io.derive.kr_breadth`` → features ``MKT:KR`` → ``build_breadth_from_features`` (what the desk
  fallback reads) gives back the same snapshot, internals and HHI;
* ``KrLakeDailyBars`` serves the old reader API (sessions, ``history_fetch`` with the view's cuts, official
  traded value and cap);
* ``collect_kr_breadth`` commits a due session once.
"""
from __future__ import annotations

import math
from dataclasses import asdict
from datetime import UTC, date, datetime
from pathlib import Path

import pytest
import stockcore

from tests.unit._kr_lake import fixture, iso, seed_kr_d1, seed_kr_reference

PIT = 1_790_000_000_000_000_000  # 2026-09-21 — the rows were received after every fixture session
NOW = 1_800_000_000_000_000_000


def _lake(tmp_path: Path, case: dict) -> tuple[Path, Path]:
    canonical = tmp_path / "lake" / "canonical"
    analysis = tmp_path / "lake" / "analysis"
    sessions = case["sessions"]
    seed_kr_d1(canonical, {s: spec["bars"] for s, spec in case["symbols"].items() if spec["bars"]}, pit_ns=PIT)
    seed_kr_reference(
        analysis, tmp_path / "staging" / "KR.sqlite", case["symbols"],
        board_as_of=sessions[0], cap_as_of=sessions[-1], master_as_of=sessions[0], ingested_at_ns=PIT,
    )
    return canonical, analysis


def _read(case: dict, canonical: Path, analysis: Path) -> dict:
    p = case["params"]
    return stockcore.bars_kr_breadth(
        str(canonical), str(analysis), [iso(d) for d in case["sessions"]], known_at_ns=NOW,
        ma_windows=p["ma_windows"], high_low_window=p["high_low_window"],
        ad_smoothing_sessions=p["ad_smoothing_sessions"], min_members=p["min_members"],
        min_window_coverage=p["min_window_coverage"],
    )


def _market(record: dict | None) -> dict | None:
    if record is None:
        return None
    return {k: v for k, v in record.items() if k != "top_n_concentration_exact"}


@pytest.fixture(scope="module")
def parity() -> dict:
    return fixture()


def test_lake_breadth_equals_the_json_ledger_path(tmp_path, parity):
    case = parity["build"]
    expected = case["expected"]
    canonical, analysis = _lake(tmp_path, case)
    out = _read(case, canonical, analysis)
    assert _market(out["market"]) == expected["snapshot"]
    assert out["boards"] == expected["boards"]
    assert out["hhi"] == expected["hhi"]
    assert out["symbols_scanned"] == expected["symbols_scanned"]
    assert out["symbols_with_anchor_bar"] == expected["symbols_with_anchor_bar"]
    assert out["lanes_adjusted"] == 0 and out["ledger_rows"] == 0
    assert out["membership"]["board_texts"] == {"KOSDAQ": 12, "KOSPI": 17}


def test_a_split_stays_on_the_tape(tmp_path, parity):
    """The JSON reader dropped 019900 whole for its 2:1 split; the view keeps it (no window crosses the
    cut), so KOSPI has one more member and one fewer absent, KOSDAQ is unchanged."""
    case = parity["build_split"]
    expected = case["expected"]
    canonical, analysis = _lake(tmp_path, case)
    out = _read(case, canonical, analysis)
    assert out["boards"]["KOSDAQ"] == expected["boards"]["KOSDAQ"]
    kospi, old = out["boards"]["KOSPI"], expected["boards"]["KOSPI"]
    assert kospi["member_count"] == old["member_count"] + 1
    assert kospi["absent_at_session"] == old["absent_at_session"] - 1
    assert kospi["corporate_action_suspect"] == 0
    assert out["symbols_with_anchor_bar"] == expected["symbols_with_anchor_bar"] + 1
    assert out["lanes_cut"] == 1


def test_features_round_trip_to_the_desk_build(tmp_path, parity):
    from stockbot_io.derive.kr_breadth import derive_rows
    from stockbot_io.jobs._open_commit import commit_partition

    from stockbot.market_data.breadth_internals import BreadthInternalsParams
    from stockbot.markets.kr.sources.krx_breadth_provider import build_breadth_from_features

    case = parity["build"]
    expected = case["expected"]
    canonical, analysis = _lake(tmp_path, case)
    features = tmp_path / "lake" / "features"
    p = case["params"]
    report, _counts = derive_rows(
        canonical, analysis, [iso(d) for d in case["sessions"]], NOW, params=p
    )
    partition = stockcore.market_features_partition("KR", report.rows[0]["ts_ns"])
    commit_partition(
        features, "features", partition, report.rows, writer_id="tests.kr_breadth", dry_run=False,
        gc_args=type("G", (), {"no_gc": True})(), now_ns=lambda: NOW, label="test",
    )
    build = build_breadth_from_features(
        case["sessions"][-1], features_root=features, now_ns=NOW,
        internals_params=BreadthInternalsParams(
            ma_windows=tuple(p["ma_windows"]), high_low_window=p["high_low_window"],
            ad_smoothing_sessions=p["ad_smoothing_sessions"], min_members=p["min_members"],
        ),
    )
    assert build.effective_anchor == case["sessions"][-1]
    assert build.provenance.stale is False and build.provenance.blank_reason is None
    assert asdict(build.snapshot) == expected["snapshot"]
    assert build.concentration_hhi == expected["hhi"]
    for board, record in expected["boards"].items():
        got = build.internals[board].to_dict()
        # Not stored as features: the per-axis blank reasons (the derive job logs them).
        assert {k: v for k, v in got.items() if k != "blank_reasons"} == {
            k: v for k, v in record.items() if k != "blank_reasons"
        }
    # A later anchor reads the latest session it finds and says it is stale; rows not yet known at
    # the reading instant are not read; no rows at all is a stated blank, never zeros.
    later = build_breadth_from_features("20260714", features_root=features, now_ns=NOW)
    assert later.effective_anchor == case["sessions"][-1] and later.provenance.stale is True
    early = build_breadth_from_features(case["sessions"][-1], features_root=features, now_ns=NOW - 10**15)
    assert early.snapshot is None and early.provenance.blank_reason.startswith("BREADTH_FEATURES_ABSENT")
    empty = build_breadth_from_features("20260710", features_root=tmp_path / "none")
    assert empty.internals == {} and empty.provenance.blank_reason.startswith("BREADTH_FEATURES_ABSENT")


def test_reader_serves_the_ledger_api(tmp_path, parity):
    from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars

    case = parity["build_split"]
    canonical, analysis = _lake(tmp_path, case)
    sessions = case["sessions"]
    reader = KrLakeDailyBars(canonical, analysis_root=analysis, known_at_ns=NOW, today=date(2026, 7, 10))
    assert reader.load_cached_trading_days(since=sessions[0], end_date=sessions[-1]) == sessions
    assert reader.load_cached_trading_days(limit=3, end_date=sessions[-1]) == sessions[-3:]
    split = case["symbols"]["019900"]["bars"]
    # Across the 2:1 split (session index 20) nothing; after it, the series.
    assert reader.history_fetch(sessions[0], sessions[-1], "019900") == ()
    after = reader.history_fetch(sessions[20], sessions[-1], "019900")
    assert [b.close for b in after] == [row[4] for row in split[20:]]
    whole = reader.history_fetch(sessions[0], sessions[-1], "010000")
    assert len(whole) == len(case["symbols"]["010000"]["bars"])
    turnover, cap = reader.official_values(sessions[-1], "011000")
    last = case["symbols"]["011000"]["bars"][-1]
    assert turnover == last[4] * last[5]
    assert cap == case["symbols"]["011000"]["official_cap"]
    # 011000 has an official (KRX) cap; 010000 does not → the value master's.
    assert case["symbols"]["010000"]["official_cap"] is None
    assert reader.official_values(sessions[-1], "010000")[1] == case["symbols"]["010000"]["cap_100m"] * 1e8
    assert math.isnan(reader.official_values(sessions[-1], "019000")[0])  # halted on the anchor
    cross = reader.official_cross_section(sessions[-1])
    assert "019000" not in cross and cross["011000"][1] == cap


def test_collect_commits_a_due_session_once(tmp_path, parity):
    from stockbot.markets.kr.market_context.kr_breadth_daily import collect_kr_breadth

    case = parity["build"]
    canonical, analysis = _lake(tmp_path, case)
    features = tmp_path / "lake" / "features"
    days = [date.fromisoformat(iso(d)) for d in case["sessions"]]

    def sessions(_market, start, end):
        return [(d, int(datetime(d.year, d.month, d.day, 6, 30, tzinfo=UTC).timestamp() * 1e9))
                for d in days if start <= d <= end]

    now = datetime.fromtimestamp(NOW // 1_000_000_000, UTC)  # after the rows were received
    first = collect_kr_breadth(
        now=now, bars_root=canonical, analysis_root=analysis, features_root=features,
        catch_up=2, sessions=sessions,
    )
    assert sorted(first.computed) == case["sessions"][-2:]
    assert first.rows_added > 0
    again = collect_kr_breadth(
        now=now, bars_root=canonical, analysis_root=analysis, features_root=features,
        catch_up=2, sessions=sessions,
    )
    assert again.computed == {} and again.already == case["sessions"][-2:]
