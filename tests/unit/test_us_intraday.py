from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from us_trade.observe.providers.kis_us_quote_feed import UsMinuteBar
from us_trade.observe.us_intraday import (
    UsIntradayRequest,
    UsIntradayThresholds,
    build_us_intraday_evidence,
    intraday_candidate_types,
)


def _request() -> UsIntradayRequest:
    return UsIntradayRequest(
        symbol="MOMO",
        prior_close=100.0,
        prior_high=102.0,
        prior_low=98.0,
        average_daily_volume20=39_000.0,
        excd="NAS",
    )


def _bars(*, count: int = 31, first_minute: int = 0) -> list[UsMinuteBar]:
    start = datetime(2026, 7, 10, 9, 30) + timedelta(minutes=first_minute)
    rows = []
    for index in range(count):
        stamp = start + timedelta(minutes=index)
        close = 103.0 + 3.0 * index / max(1, count - 2)
        rows.append(UsMinuteBar(
            date=stamp.strftime("%Y%m%d"),
            time=stamp.strftime("%H%M%S"),
            open=103.0 if index == 0 else close - 0.08,
            high=close + 0.1,
            low=close - 0.15,
            close=close,
            volume=200.0,
        ))
    return rows


def test_complete_minutes_produce_actual_gap_and_time_adjusted_momentum() -> None:
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)  # 10:00:30 ET
    evidence = build_us_intraday_evidence(_request(), _bars(), now=now)

    assert evidence is not None
    assert evidence.completed_bars == 30  # forming 10:00 ET bar is excluded
    assert evidence.open == 103.0
    assert evidence.last < _bars()[-1].close
    assert evidence.gap_pct == pytest.approx(3.0)
    assert evidence.projected_rvol == pytest.approx(2.0)
    assert evidence.orb_high > evidence.open
    assert evidence.orb_high_15m >= evidence.orb_high
    assert intraday_candidate_types(
        evidence,
        prior_high=102.0,
        corporate_action_suspected=False,
        thresholds=UsIntradayThresholds(),
    ) == ("GAP_FOLLOW", "INTRADAY_MOMENTUM")


def test_missing_opening_bar_never_invents_an_open_or_gap() -> None:
    now = datetime(2026, 7, 10, 14, 30, tzinfo=UTC)
    assert build_us_intraday_evidence(
        _request(), _bars(count=30, first_minute=1), now=now,
    ) is None


def test_corporate_action_suspicion_blocks_both_intraday_strategy_types() -> None:
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)
    evidence = build_us_intraday_evidence(_request(), _bars(), now=now)
    assert evidence is not None
    assert intraday_candidate_types(
        evidence,
        prior_high=102.0,
        corporate_action_suspected=True,
        thresholds=UsIntradayThresholds(),
    ) == ()
