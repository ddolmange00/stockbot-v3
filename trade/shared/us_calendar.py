"""NYSE trading-day / early-close calendar — rule-computed, pure stdlib (U2).

Fourth US kernel module (after ``us_session``/``us_tick``/``us_cost_model``): supplies the
holiday + early-close verdicts that ``us_session.py`` deliberately takes as caller inputs.
Unlike the KR calendar (irregular lunar holidays → KIS API, ``kis/holiday_calendar.py``),
the NYSE regular calendar is fully deterministic (``us_flow/observe/research.md §1``):

  - Observance SSOT = NYSE Rule 7.2 (SEC FR-2021-21740): a fixed-date holiday falling on
    Saturday is observed the preceding Friday, on Sunday the following Monday. Sole
    Saturday exception: New Year's Day is NOT observed (accounting-period carve-out —
    nyse.com 2028 footnote verbatim + 2000/2005/2011/2022 precedents).
  - Good Friday = Western Gregorian Easter (Meeus/Jones/Butcher computus) minus 2 days.
  - Early closes (13:00 ET regular close, ``us_session.US_EARLY_CLOSE``): Black Friday
    (every year), Jul 3 and Dec 24 only when they fall Mon-Thu. Not codified in Rule 7.2 —
    multi-year empirical rule, pinned against published 2026/2027/2028 calendars in tests.

What rules CANNOT know: unannounced ad-hoc closures (mourning days, disasters — e.g.
2025-01-09 Carter funeral). Those live in ``US_AD_HOC_CLOSURES`` (updated on announcement)
plus a yearly cross-check of the published nyse.com calendar (research §4 P-U2-3).

Validity domain: 2022+ (Juneteenth became an NYSE holiday in 2022; earlier years would
need it excluded — this module does not model pre-2022 history).
"""
from __future__ import annotations

from datetime import date, timedelta
from functools import cache

# Unannounced/announced ad-hoc full-day closures the rules cannot derive (P-U2-3).
# Append announced dates here; keep entries sorted and commented with the reason.
#
# W6-f(2026-09-06) 실측으로 확정: 아래 두 날짜는 규칙 캘린더가 개장일이라 말하지만 **NYSE 는
# 닫혀 있었다**. 근거 3중 — ①10년 일봉 probe 에서 AAPL/MSFT/JNJ/KO 넷 다 그 날짜 봉이 없다
# ②운영 원장 ``data/us/state/us_market_ohlcv_history/`` 에 ``US_20250109.json`` 이 없다(전
# 유니버스 벌크가 그날 0행) ③``us_flow/observe/research.md §1`` 이 2025-01-09 을 임시 휴장 예로
# 명시한다. 비워 두면 그 날짜를 지나는 모든 창이 :func:`daily_series_integrity` 에서 영구히
# 결번(GAPPED)으로 잡혀 측정이 오염된다.
# ⚠️ 2016-09 이전 임시 휴장(예: 2012 허리케인 샌디)은 **열거하지 않았다** — 그 구간을 백필할
# 때 같은 방법(전 유니버스 0행 날짜 대조)으로 확인해 추가한다.
US_AD_HOC_CLOSURES: frozenset[date] = frozenset(
    {
        date(2018, 12, 5),  # National Day of Mourning — George H. W. Bush
        date(2025, 1, 9),   # National Day of Mourning — Jimmy Carter
    }
)

_MON, _THU, _SAT, _SUN = 0, 3, 5, 6
_JUNETEENTH_FIRST_NYSE_YEAR = 2022


def _easter(year: int) -> date:
    """Western Gregorian Easter Sunday (Meeus/Jones/Butcher computus — deterministic)."""
    a = year % 19
    b, c = divmod(year, 100)
    d, e = divmod(b, 4)
    f = (b + 8) // 25
    g = (b - f + 1) // 3
    h = (19 * a + b - d - g + 15) % 30
    i, k = divmod(c, 4)
    l_ = (32 + 2 * e + 2 * i - h - k) % 7
    m = (a + 11 * h + 22 * l_) // 451
    month, day = divmod(h + l_ - 7 * m + 114, 31)
    return date(year, month, day + 1)


def _nth_weekday(year: int, month: int, weekday: int, n: int) -> date:
    first = date(year, month, 1)
    return first + timedelta(days=(weekday - first.weekday()) % 7 + 7 * (n - 1))


def _last_weekday(year: int, month: int, weekday: int) -> date:
    nxt = date(year + 1, 1, 1) if month == 12 else date(year, month + 1, 1)
    last = nxt - timedelta(days=1)
    return last - timedelta(days=(last.weekday() - weekday) % 7)


def _observed(d: date, *, saturday_observed: bool) -> date | None:
    """Rule 7.2 observance for a fixed-date holiday. None = not observed at all."""
    if d.weekday() == _SAT:
        return d - timedelta(days=1) if saturday_observed else None
    if d.weekday() == _SUN:
        return d + timedelta(days=1)
    return d


@cache
def us_market_holidays(year: int) -> frozenset[date]:
    """All NYSE full-day holidays of ``year`` as OBSERVED dates (regular calendar only)."""
    fixed: tuple[tuple[date, bool], ...] = (
        (date(year, 1, 1), False),   # New Year's — Saturday NOT observed (Rule 7.2 exception)
        (date(year, 7, 4), True),    # Independence Day
        (date(year, 12, 25), True),  # Christmas
    )
    if year >= _JUNETEENTH_FIRST_NYSE_YEAR:
        fixed += ((date(year, 6, 19), True),)  # Juneteenth
    days = {obs for d, sat in fixed if (obs := _observed(d, saturday_observed=sat)) is not None}
    days.add(_nth_weekday(year, 1, _MON, 3))       # MLK Day
    days.add(_nth_weekday(year, 2, _MON, 3))       # Washington's Birthday
    days.add(_easter(year) - timedelta(days=2))    # Good Friday
    days.add(_last_weekday(year, 5, _MON))         # Memorial Day
    days.add(_nth_weekday(year, 9, _MON, 1))       # Labor Day
    days.add(_nth_weekday(year, 11, _THU, 4))      # Thanksgiving
    return frozenset(days)


@cache
def us_early_close_days(year: int) -> frozenset[date]:
    """13:00-ET early-close trading days of ``year`` (research §1 three conditions).

    Jul 3 / Dec 24 shorten only when they fall Mon-Thu: on Friday the adjacent Saturday
    holiday is observed ON them (full closure wins), on Sat/Sun they are not trading days,
    and the surrounding Friday stays a REGULAR full session (2021/2022 published precedents).
    """
    days = {_nth_weekday(year, 11, _THU, 4) + timedelta(days=1)}  # Black Friday — every year
    for candidate in (date(year, 7, 3), date(year, 12, 24)):
        if candidate.weekday() <= _THU:
            days.add(candidate)
    return frozenset(days)


def _parse_yyyymmdd(yyyymmdd: str) -> date | None:
    if not (isinstance(yyyymmdd, str) and len(yyyymmdd) == 8 and yyyymmdd.isdigit()):
        return None
    try:
        return date(int(yyyymmdd[:4]), int(yyyymmdd[4:6]), int(yyyymmdd[6:8]))
    except ValueError:
        return None


class UsTradingCalendar:
    """Rule-computed NYSE calendar satisfying the shared ``TradingDayCalendar`` Protocol.

    ``is_open_day`` returns ``None`` only for malformed input (the Protocol's don't-fabricate
    rule) — well-formed dates always get a computed verdict, so there is no V2-style silent
    "unknown year = every weekday open" hole. ``is_early_close_day`` is the additive method
    that closes the U1 latent gap §3-b② (the Protocol itself stays untouched — KR consumers
    never need it).
    """

    def __init__(self, *, ad_hoc_closures: frozenset[date] = US_AD_HOC_CLOSURES) -> None:
        self._ad_hoc = ad_hoc_closures

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        d = _parse_yyyymmdd(yyyymmdd)
        return None if d is None else self.is_trading_day(d)

    def is_trading_day(self, d: date) -> bool:
        if d.weekday() >= _SAT or d in self._ad_hoc:
            return False
        return d not in us_market_holidays(d.year)

    def is_early_close_day(self, d: date) -> bool:
        return self.is_trading_day(d) and d in us_early_close_days(d.year)

    def trading_days_between(self, start: date, end: date) -> list[date]:
        """Ascending trading days in ``[start, end]`` (both ends inclusive)."""
        out: list[date] = []
        cur = start
        while cur <= end:
            if self.is_trading_day(cur):
                out.append(cur)
            cur += timedelta(days=1)
        return out
