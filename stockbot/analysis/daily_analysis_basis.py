"""Build a separate completed daily set; original bars remain stored and unchanged."""
from __future__ import annotations

import hashlib
import json
from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from importlib.metadata import version
from zoneinfo import ZoneInfo

from stockbot.analysis.build_chart_series import _assemble
from stockbot.markets.kr.calendar.kr_calendar import KR_AD_HOC_CLOSURES
from stockbot.shared.calendar_sessions import is_trading_session, session_bounds_ns
from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.daily_analysis_basis import DailyAnalysisBasis

SessionResolver = Callable[[str, str], tuple[int, int] | None]


def verify_completed_daily_derivation(
    source: ChartSeries, completed: ChartSeries, basis: DailyAnalysisBasis,
) -> None:
    """Prove archive membership/values against the recorded receipt, without
    replacing its historical calendar with today's calendar. Calendar validity
    remains the producer's pinned evidence; this is not a new close observation.
    """
    if (basis.status not in {"READY", "PARTIAL"}
            or source.bar_set_id != basis.source_bar_revision
            or completed.bar_set_id != basis.completed_bar_revision
            or source.market != basis.market or source.interval != "1d"
            or source.timezone != ("Asia/Seoul" if source.market == "KR" else "America/New_York")
            or source.as_of != basis.cutoff):
        raise ValueError("completed daily derivation source/basis mismatch")
    if any(reason == "CALENDAR_UNKNOWN" for _, reason in basis.exclusions):
        raise ValueError("completed daily derivation calendar is unknown")
    excluded = {day for day, _ in basis.exclusions}
    if not excluded <= {bar.date for bar in source.bars}:
        raise ValueError("completed daily exclusions are not in the source")
    included = tuple(bar for bar in source.bars if bar.date not in excluded)
    if (len(included) != basis.included_count or not included
            or included[-1].date != basis.completed_through):
        raise ValueError("completed daily derivation membership/count mismatch")
    kwargs = {name: getattr(source, name) for name in (
        "symbol", "market", "interval", "adjusted", "timezone", "source", "as_of", "gap_count",
    )}
    raw_check = _assemble(**kwargs, session=source.session, chart_bars=source.bars)
    expected = _assemble(**kwargs, session=f"{source.market}_COMPLETED_REGULAR", chart_bars=included)
    if raw_check.to_dict() != source.to_dict() or expected.to_dict() != completed.to_dict():
        raise ValueError("completed daily derivation archive content mismatch")


def _session(market: str, day: str) -> tuple[int, int] | None:
    return session_bounds_ns(market, day) if is_trading_session(market, day) else None


def completed_daily_series(
    source: ChartSeries, *, resolve_session: SessionResolver | None = None,
    calendar_revision: str | None = None,
) -> tuple[ChartSeries | None, DailyAnalysisBasis]:
    if source.interval != "1d" or source.market not in {"KR", "US"}:
        raise ValueError("completed daily research requires KR/US 1d bars")
    if source.timezone != ("Asia/Seoul" if source.market == "KR" else "America/New_York"):
        raise ValueError("daily bar timezone differs from the declared exchange")
    cutoff = datetime.fromisoformat(source.as_of.replace("Z", "+00:00"))
    local_day = cutoff.astimezone(ZoneInfo(source.timezone)).date().isoformat()
    epoch = datetime(1970, 1, 1, tzinfo=UTC)
    delta = cutoff.astimezone(UTC) - epoch
    cutoff_ns = (delta.days * 86400 + delta.seconds) * 10**9 + delta.microseconds * 1000
    resolver = resolve_session or _session
    if resolve_session is not None and not calendar_revision:
        raise ValueError("injected session source requires explicit revision")
    try:
        calendar_source = calendar_revision or (
            f"exchange_calendars:{version('exchange-calendars')}|kr_closures:{','.join(sorted(KR_AD_HOC_CLOSURES))}"
        )
    except Exception as exc:
        calendar_source = f"calendar_unavailable:{type(exc).__name__}"
    included = []
    excluded = []
    witnesses = []
    last_close = None
    unknown = False
    for bar in source.bars:
        try:
            bounds = resolver(source.market, bar.date)
            if bounds is None:
                excluded.append((bar.date, "CLOSED_SESSION"))
                witnesses.append((bar.date, "CLOSED"))
                continue
            opening, closing = bounds
            if (isinstance(opening, bool) or isinstance(closing, bool)
                    or not isinstance(opening, int) or not isinstance(closing, int) or opening >= closing):
                raise ValueError("invalid session boundary")
            witnesses.append((bar.date, opening, closing))
            if cutoff_ns < opening:
                excluded.append((bar.date, "PRE_SESSION" if bar.date == local_day else "FUTURE"))
            elif cutoff_ns < closing:
                excluded.append((bar.date, "FORMING"))
            else:
                included.append(bar)
                last_close = closing
        except Exception as exc:
            unknown = True
            excluded.append((bar.date, "CALENDAR_UNKNOWN"))
            witnesses.append((bar.date, "UNKNOWN", type(exc).__name__))
    digest = hashlib.sha256(json.dumps([calendar_source, witnesses], separators=(",", ":")).encode()).hexdigest()[:24]
    completed = None
    if included and not unknown:
        completed = _assemble(
            symbol=source.symbol, market=source.market, interval=source.interval, adjusted=source.adjusted,
            timezone=source.timezone, session=f"{source.market}_COMPLETED_REGULAR", source=source.source,
            as_of=source.as_of, gap_count=source.gap_count, chart_bars=tuple(included),
        )
    corrupt = any(reason == "CLOSED_SESSION" for _, reason in excluded)
    status = "NOT_READY" if completed is None else "PARTIAL" if corrupt else "READY"
    reason = ("실제 세션 경계 미확인 — 완료 일봉 분석 보류" if unknown
              else "기준 시각에 완료된 일봉 없음" if completed is None
              else "원본의 휴장일 봉 제외 — 원천 자료 정합성 확인 필요" if corrupt else None)
    receipt = DailyAnalysisBasis(
        market=source.market, cutoff=source.as_of, source_bar_revision=source.bar_set_id,
        completed_bar_revision=completed.bar_set_id if completed else None,
        calendar_revision=f"session_bounds_{digest}",
        calendar_source=calendar_source,
        completed_through=included[-1].date if completed else None,
        completed_at=(epoch + timedelta(microseconds=last_close // 1000)).isoformat() if completed else None,
        included_count=len(included) if completed else 0, exclusions=tuple(excluded), status=status, blank_reason=reason,
    )
    return completed, receipt
