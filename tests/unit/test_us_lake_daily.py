"""US daily bars from the lake — the reader and the breadth kernel that replaced the per-date JSON ledgers.

Pinned:

* a session is *available* only when the lineage says it was collected **and** it is a cross-section
  (≥ half the reference count) — the runner's 135 symbols on a day the atlas has not collected are
  not "the market";
* a bar is its highest revision known at the reading instant (a later correction is invisible
  before it was received);
* the Rust breadth over the lake (``stockcore.bars_breadth_internals``) equals the Python kernel
  (``stockbot.market_data.breadth_internals``) fed the same bars through the reader.
"""

from __future__ import annotations

from datetime import date

import pytest

from stockbot.market_data.breadth_internals import BreadthInternalsAccumulator
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_lake_daily import UsLakeDailyBars
from stockbot.markets.us.sources.us_market_daily import (
    CORPORATE_ACTION_LOG_RETURN_LIMIT,
    has_corporate_action_jump,
)
from tests.unit._us_lake import seed_us_d1

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "bars_breadth_internals"):
    pytest.skip("installed stockcore predates bars_daily_panel/bars_breadth_internals", allow_module_level=True)

CAL = UsTradingCalendar()
LATEST = date(2026, 7, 10)
DAYS = CAL.trading_days_between(date(2025, 4, 1), LATEST)[-260:]
PIT = 1_790_000_000 * 10**9  # 2026-09-21 — after every session above


def panel() -> dict[str, dict[date, float]]:
    """13 symbols rising, 12 falling, one with a 2:1 split 40 sessions ago."""
    out: dict[str, dict[date, float]] = {}
    for i in range(13):
        out[f"U{i:02d}"] = {d: (10.0 + i) * 1.01 ** k for k, d in enumerate(DAYS)}
    for i in range(12):
        out[f"D{i:02d}"] = {d: (500.0 + i) * 0.995 ** k for k, d in enumerate(DAYS)}
    out["SPLT"] = {d: (200.0 if k < len(DAYS) - 40 else 100.0) * (1 + 0.001 * k) for k, d in enumerate(DAYS)}
    return out


@pytest.fixture()
def lake(tmp_path):
    root = tmp_path / "canonical"
    seed_us_d1(root, panel(), pit_ns=PIT)
    return root


def test_available_sessions_need_collection_and_a_cross_section(tmp_path, lake) -> None:
    extra = date(2026, 7, 13)  # the next session: three symbols, no full collection
    seed_us_d1(lake, {s: {extra: 50.0} for s in ("U00", "U01", "U02")}, pit_ns=PIT)
    nocover = date(2026, 7, 14)  # rows of everyone, but no coverage marker
    seed_us_d1(lake, {s: {nocover: 50.0} for s in panel()}, pit_ns=PIT, covered=())
    reader = UsLakeDailyBars(lake, calendar=CAL, today=date(2026, 7, 14))
    days = reader.load_cached_trading_days(since="20260601", end_date="20260714")
    assert days[-1] == "20260710"
    assert "20260713" not in days and "20260714" not in days
    assert days == [d.strftime("%Y%m%d") for d in DAYS if d >= date(2026, 6, 1)]
    assert reader.load_cached_trading_days(since="20260601", end_date="20260714", limit=2) == [
        "20260709", "20260710"]


def test_bar_series_reads_the_known_revision_and_keeps_missing_symbols_visible(lake) -> None:
    corrected = PIT + 3600 * 10**9
    seed_us_d1(lake, {"U00": {LATEST: 77.0}}, pit_ns=corrected)  # same source, new value = revision 1
    now = UsLakeDailyBars(lake, calendar=CAL, today=LATEST)
    bars = now.bar_series(["U00", "NONE"], start="20260701", end="20260710")
    assert bars["NONE"] == ()
    assert bars["U00"][-1].date == "20260710" and bars["U00"][-1].close == 77.0
    before = UsLakeDailyBars(lake, calendar=CAL, known_at_ns=corrected - 1, today=LATEST)
    assert before.bar_series(["U00"], start="20260710", end="20260710")["U00"][-1].close == round(
        panel()["U00"][LATEST], 4)
    nothing = UsLakeDailyBars(lake, calendar=CAL, known_at_ns=PIT - 1, today=LATEST)
    assert nothing.bar_series(["U00"], start="20260701", end="20260710") == {"U00": ()}


def test_rust_breadth_over_the_lake_equals_the_python_kernel(lake) -> None:
    axis = DAYS[-253:]
    out = stockcore.bars_breadth_internals(
        str(lake), "US", [d.isoformat() for d in axis], ca_log_return_limit=CORPORATE_ACTION_LOG_RETURN_LIMIT,
    )
    reader = UsLakeDailyBars(lake, calendar=CAL, today=LATEST)
    keys = [d.strftime("%Y%m%d") for d in axis]
    acc = BreadthInternalsAccumulator(keys, ca_jump=has_corporate_action_jump)
    for symbol, bars in reader.bar_series(sorted(panel()), start=keys[0], end=keys[-1]).items():
        acc.add(symbol, bars)
    expected = acc.snapshot().to_dict()
    assert out["snapshot"] == expected
    assert (expected["advances"], expected["declines"]) == (14, 12)  # the split symbol rises too
    assert expected["corporate_action_suspect"] == 1
    assert out["invalid_bars"] == 0 and out["symbols_seen"] == 26


def test_breadth_without_enough_members_is_none_not_zero(tmp_path) -> None:
    root = tmp_path / "thin"
    seed_us_d1(root, dict(list(panel().items())[:5]), pit_ns=PIT)
    out = stockcore.bars_breadth_internals(str(root), "US", [d.isoformat() for d in DAYS[-253:]])
    assert out["snapshot"] is None and out["symbols_seen"] == 5
