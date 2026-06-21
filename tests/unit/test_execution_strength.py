"""체결강도 (execution strength) 신호 + signal_enrichment 배선 (T4/AB-0002)."""
from __future__ import annotations

from datetime import datetime
from zoneinfo import ZoneInfo

import pytest

from engine.shared.market_data.kis_minute_records import MinuteBar
from engine.signals.flow_signals.execution_strength import (
    ExecutionStrengthParams,
    compute_execution_strength,
)
from v3_discord.scanner.signal_enrichment import (
    TAG_EXEC_STRONG_BUY,
    TAG_EXEC_STRONG_SELL,
    enrich_intraday,
    execution_strength_vote,
)

_KST = ZoneInfo("Asia/Seoul")


def _bar(hh, mm, *, open_, close, vol=1000.0, day=4):
    hi = max(open_, close)
    lo = min(open_, close)
    return MinuteBar(
        timestamp=datetime(2026, 6, day, hh, mm, tzinfo=_KST),
        open=open_, high=hi, low=lo, close=close, volume=vol,
    )


def _green(hh, mm, vol=1000.0):
    return _bar(hh, mm, open_=100.0, close=101.0, vol=vol)  # close>open


def _red(hh, mm, vol=1000.0):
    return _bar(hh, mm, open_=101.0, close=100.0, vol=vol)  # close<open


def _doji(hh, mm, vol=1000.0):
    return _bar(hh, mm, open_=100.0, close=100.0, vol=vol)  # close==open


# ----------------------------------------------------- compute


def test_all_green_is_full_buy_strength():
    bars = [_green(9, m) for m in range(1, 8)]  # 7 green
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.buy_strength_pct == 100.0
    assert s.is_strong_buy is True
    assert s.is_strong_sell is False
    assert s.up_volume == 7000.0 and s.down_volume == 0.0


def test_seventy_pct_is_strong_buy_boundary():
    # green 7000, red 3000 → exactly 70.0% == strong_buy threshold (>=). +3 doji to meet min_bars.
    bars = [_green(9, 1, vol=7000), _red(9, 2, vol=3000)] + [_doji(9, m) for m in range(3, 6)]
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.buy_strength_pct == pytest.approx(70.0)
    assert s.is_strong_buy is True


def test_strong_sell():
    bars = [_red(9, 1, vol=8000), _green(9, 2, vol=2000)] + [_doji(9, m) for m in range(3, 6)]
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.buy_strength_pct == pytest.approx(20.0)
    assert s.is_strong_sell is True
    assert s.is_strong_buy is False


def test_neutral_is_neither():
    bars = [_green(9, 1, vol=5000), _red(9, 2, vol=5000)] + [_doji(9, m) for m in range(3, 6)]
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.buy_strength_pct == 50.0
    assert s.is_strong_buy is False and s.is_strong_sell is False


def test_doji_and_zero_vol_excluded():
    # doji + zero-vol bars don't count; only the green/red volume.
    bars = [_green(9, 1, vol=1000), _red(9, 2, vol=1000), _doji(9, 3, vol=9999),
            _green(9, 4, vol=0.0), _green(9, 5, vol=1000)]
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.total_volume == 3000.0  # 2 green(1000+1000) + 1 red(1000); doji & zero-vol excluded
    assert s.buy_strength_pct == pytest.approx(66.7, abs=0.1)


def test_insufficient_bars_is_none():
    bars = [_green(9, m) for m in range(1, 4)]  # 3 < min_bars=5
    assert compute_execution_strength(bars) is None


def test_all_doji_total_zero_is_none():
    bars = [_doji(9, m) for m in range(1, 8)]
    assert compute_execution_strength(bars) is None


def test_nxt_pre_after_bars_excluded():
    # 08:30 (NXT pre) and 16:00 (NXT after) must be filtered out by the session gate;
    # only the 5 regular-session green bars count.
    bars = [_bar(8, 30, open_=100.0, close=200.0, vol=99999)] + [_green(9, m) for m in range(1, 6)] \
        + [_bar(16, 0, open_=200.0, close=100.0, vol=99999)]
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.bars_analyzed == 5
    assert s.buy_strength_pct == 100.0  # the huge NXT red bar did not drag it down


def test_rounded_display_does_not_flip_threshold():
    # up 6996 / total 10000 = 69.96% raw → round 70.0 displayed, but raw < 70 → NOT strong buy.
    bars = [_green(9, 1, vol=6996), _red(9, 2, vol=3004)] + [_doji(9, m) for m in range(3, 6)]
    s = compute_execution_strength(bars)
    assert s is not None
    assert s.buy_strength_pct == 70.0      # display rounds up
    assert s.is_strong_buy is False         # but threshold compares the raw 69.96


def test_lookback_uses_only_recent_bars():
    # 5 old green (09:01-05) then 5 recent red (09:06-10). Whole-session → 50%; lookback=5 → 0% sell.
    bars = [_green(9, m) for m in range(1, 6)] + [_red(9, m) for m in range(6, 11)]
    whole = compute_execution_strength(bars)
    assert whole is not None and whole.buy_strength_pct == 50.0
    recent = compute_execution_strength(bars, ExecutionStrengthParams(lookback_bars=5))
    assert recent is not None
    assert recent.bars_analyzed == 5
    assert recent.buy_strength_pct == 0.0   # last 5 all red
    assert recent.is_strong_sell is True


def test_params_validation():
    with pytest.raises(ValueError):
        ExecutionStrengthParams(strong_buy_pct=30.0, strong_sell_pct=70.0)  # sell < buy required
    with pytest.raises(ValueError):
        ExecutionStrengthParams(min_bars=0)
    with pytest.raises(ValueError):
        ExecutionStrengthParams(lookback_bars=0)  # None or >=1


# ----------------------------------------------------- vote + enrich


def test_vote_strong_buy_tag():
    bars = [_green(9, m) for m in range(1, 7)]
    v = execution_strength_vote(bars)
    assert v is not None
    assert v.votes == [TAG_EXEC_STRONG_BUY]
    assert v.family_scores == {}  # measure-then-weight: no ranking weight


def test_vote_strong_sell_tag():
    bars = [_red(9, m) for m in range(1, 7)]
    v = execution_strength_vote(bars)
    assert v is not None
    assert v.votes == [TAG_EXEC_STRONG_SELL]


def test_vote_neutral_is_none():
    bars = [_green(9, 1, vol=5000), _red(9, 2, vol=5000)] + [_doji(9, m) for m in range(3, 6)]
    assert execution_strength_vote(bars) is None


class _FakeIntradayProvider:
    def __init__(self, bars):
        self._bars = bars

    def get_intraday_bars(self, symbol):
        return self._bars


def test_enrich_intraday_includes_exec_strength():
    bars = [_green(9, m) for m in range(1, 7)]
    votes = enrich_intraday("005930", intraday_provider=_FakeIntradayProvider(bars))
    engines = {v.engine_name for v in votes}
    assert "execution_strength" in engines
    exec_vote = next(v for v in votes if v.engine_name == "execution_strength")
    assert exec_vote.votes == [TAG_EXEC_STRONG_BUY]
    assert exec_vote.family_scores == {}


def test_enrich_intraday_no_provider_is_empty():
    assert enrich_intraday("005930") == []
