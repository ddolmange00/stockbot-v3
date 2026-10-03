"""Actual market completion gates and one shared research input set."""
from __future__ import annotations

from dataclasses import replace
from datetime import date

import pytest

from stockbot.analysis.build_chart_series import _assemble
from stockbot.analysis.build_company_analysis import derive_technicals
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.shared.calendar_sessions import exchange_sessions
from stockbot.shared.contracts.chart_series import ChartBar
from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError, MarketSnapshot
from stockbot.shared.contracts.daily_analysis_basis import DailyAnalysisBasis


def source(market, cutoff, dates, *, last_price=100):
    bars = tuple(ChartBar(date=day, open=100, high=max(101, last_price) if i == len(dates)-1 else 101,
                          low=99, close=last_price if i == len(dates)-1 else 100, volume=1000)
                 for i, day in enumerate(dates))
    return _assemble(symbol="005930" if market == "KR" else "AAPL", market=market, interval="1d",
                     adjusted=True, timezone="Asia/Seoul" if market == "KR" else "America/New_York",
                     session="AS_OF", source="fixture", as_of=cutoff, gap_count=0, chart_bars=bars)


def test_forming_bar_changes_cannot_change_any_completed_research_indicator_or_level():
    dates = [day.isoformat() for day, _ in exchange_sessions("KR", date(2026, 6, 12), date(2026, 7, 30))]
    raw = source("KR", "2026-07-30T01:00:00Z", dates)
    altered = source("KR", raw.as_of, dates, last_price=100000)
    before = raw.to_dict()
    completed, receipt = completed_daily_series(raw)
    after, after_receipt = completed_daily_series(altered)
    assert completed.bar_set_id == after.bar_set_id and receipt.revision != after_receipt.revision
    assert raw.to_dict() == before and receipt.exclusions == (("2026-07-30", "FORMING"),)
    assert receipt.completed_through == "2026-07-29" and receipt.status == "READY"
    market = MarketSnapshot(price=105, price_as_of=raw.as_of, bar_revision=completed.bar_set_id, daily_basis=receipt)
    tech = derive_technicals(completed, market, benchmark_label=None, benchmark_closes=None)
    other = derive_technicals(after, replace(market, daily_basis=after_receipt), benchmark_label=None, benchmark_closes=None)
    assert tech.sma20 == other.sma20 == 100
    assert tech.atr14 == other.atr14 == 2
    assert tech.prior_high == other.prior_high == 101
    assert tech.vp_poc == other.vp_poc and tech.swing_support == other.swing_support
    assert tech.bar_count == receipt.included_count == len(dates)-1
    assert tech.daily_basis == receipt
    with pytest.raises(CompanyAnalysisContractError, match="after technical cutoff"):
        replace(tech, as_of="2026-07-29T01:00:00Z")
    assert DailyAnalysisBasis.from_dict(receipt.to_dict()) == receipt
    with pytest.raises(CompanyAnalysisContractError, match="input bars differ"):
        derive_technicals(raw, market, benchmark_label=None, benchmark_closes=None)


@pytest.mark.parametrize("cutoff,ready", [
    ("2026-11-27T17:59:59+00:00", False), ("2026-11-27T18:00:00+00:00", True),
])
def test_us_early_close_is_admitted_at_actual_close_not_standard_four_pm(cutoff, ready):
    completed, receipt = completed_daily_series(source("US", cutoff, ["2026-11-27"]))
    assert (completed is not None) == ready
    assert receipt.status == ("READY" if ready else "NOT_READY")
    if ready:
        assert receipt.completed_at == "2026-11-27T18:00:00+00:00"


def test_kr_delayed_open_and_measured_holidays_have_no_invented_completed_bar():
    completed, receipt = completed_daily_series(source("KR", "2026-01-02T00:30:00Z", ["2025-12-30", "2026-01-02"]))
    assert receipt.exclusions == (("2026-01-02", "PRE_SESSION"),)
    assert completed.bars[-1].date == "2025-12-30"
    completed, receipt = completed_daily_series(source("KR", "2026-06-04T08:00:00Z", ["2026-06-02", "2026-06-03", "2026-06-04"]))
    assert receipt.status == "PARTIAL" and receipt.exclusions == (("2026-06-03", "CLOSED_SESSION"),)
    assert [bar.date for bar in completed.bars] == ["2026-06-02", "2026-06-04"]


def test_unknown_calendar_blocks_the_set_and_does_not_assume_prior_days_are_complete():
    def unknown(market, day):
        raise ValueError("date not covered")
    raw = source("KR", "2026-07-30T01:00:00Z", ["2026-07-28", "2026-07-29"])
    completed, receipt = completed_daily_series(raw, resolve_session=unknown, calendar_revision="fixture:missing")
    assert completed is None and receipt.status == "NOT_READY" and receipt.included_count == 0
    assert receipt.completed_through is None and all(reason == "CALENDAR_UNKNOWN" for _, reason in receipt.exclusions)
    assert "미확인" in receipt.blank_reason
    with pytest.raises(ValueError, match="explicit revision"):
        completed_daily_series(raw, resolve_session=unknown)


def test_future_completion_receipt_or_mismatched_pin_cannot_become_ready():
    _, receipt = completed_daily_series(source("US", "2026-11-27T18:30:00Z", ["2026-11-27"]))
    with pytest.raises(ValueError, match="known by cutoff"):
        replace(receipt, completed_at="2026-11-27T19:00:00Z")
    with pytest.raises(CompanyAnalysisContractError, match="bar revision differs"):
        MarketSnapshot(price=100, price_as_of=receipt.cutoff, bar_revision="another", daily_basis=receipt)
