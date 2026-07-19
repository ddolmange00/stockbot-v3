"""Time utilities — timezone-aware helpers."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from zoneinfo import ZoneInfo

from trade.shared.market_session import (
    KR_CONTINUOUS_CLOSE as _KR_CONTINUOUS_CLOSE,
)
from trade.shared.market_session import (
    KR_CONTINUOUS_OPEN as _KR_CONTINUOUS_OPEN,
)
from trade.shared.market_session import TradingDayCalendar

# A market's "trading date" is its CALENDAR date in the exchange's local timezone, not UTC.
# KR opens 09:00 KST (00:00 UTC) and the scanner writes premarket candidates in the KST early
# morning (= prior UTC day); comparing those against a UTC "today" would reject same-day files.
MARKET_TIMEZONES: dict[str, str] = {
    "KR": "Asia/Seoul",
    "US": "America/New_York",
}

# KRX 정규장 세션 시각(09:00 접속매매 시작 / 15:20 접속매매 종료)의 canonical SSOT =
# engine/shared/market_data/market_session.py (audit 2026-06-10: 리터럴 재선언 금지, 드리프트 차단).
# 진입 윈도우는 접속매매 구간만 — 시가/마감 단일가 동시호가는 연속체결 의미가 없어 제외.


def utc_now() -> datetime:
    return datetime.now(UTC)


def utc_now_iso() -> str:
    return utc_now().isoformat()


def trading_date_str(dt: datetime | None = None) -> str:
    """Return YYYY-MM-DD for the given datetime (or now) in UTC."""
    if dt is None:
        dt = utc_now()
    return dt.strftime("%Y-%m-%d")


def market_trading_date(market: str, dt: datetime | None = None) -> str:
    """Return YYYY-MM-DD for `market` in its exchange-local timezone.

    Raises KeyError for an unknown market (callers validate against MARKETS first). `dt`
    defaults to now; if given it must be timezone-aware (UTC instants are fine -- they are
    converted into the market timezone before the date is taken).
    """
    tz = ZoneInfo(MARKET_TIMEZONES[market])
    base = dt if dt is not None else utc_now()
    return base.astimezone(tz).strftime("%Y-%m-%d")


def is_kr_continuous_session(
    dt: datetime | None = None, *, calendar: TradingDayCalendar | None = None
) -> bool:
    """True if `dt` is within KRX continuous trading (Mon-Fri, 09:00-15:20 KST).

    ENTRY GATE ONLY. New entries are placed only during continuous competitive matching;
    the pre-open (08:30-09:00) and closing (15:20-15:30) single-price call auctions are
    excluded. Exits must NEVER be time-gated by this — a protective (synthetic) stop has
    to act regardless of session (the loop's EXIT-always-allowed invariant) — so the loop
    applies this predicate to entries only.

    `dt` defaults to now (UTC); if given it must be timezone-aware (a UTC instant is
    converted to KST first). A naive datetime raises rather than guessing a zone — an
    order gate must not run on an ambiguous wall clock.

    PUBLIC HOLIDAYS: by default (``calendar=None``) NOT handled here (no exchange calendar) —
    on a KRX holiday the broker rejects the order and the data-staleness gate halts entries;
    this predicate then only excludes weekends and out-of-window times (byte-identical legacy).
    When a ``calendar`` is injected, a confirmed non-open day (is_open_day False) returns False;
    is_open_day None (unknown / API unavailable) falls back to the weekday-only verdict (원칙 A —
    모름을 휴장으로 날조하지 않는다).
    """
    if dt is not None and dt.tzinfo is None:
        raise ValueError("is_kr_continuous_session requires a timezone-aware datetime")
    base = dt if dt is not None else utc_now()
    local = base.astimezone(ZoneInfo(MARKET_TIMEZONES["KR"]))
    if local.weekday() >= 5:  # Saturday (5) / Sunday (6): no session
        return False
    if calendar is not None and calendar.is_open_day(local.strftime("%Y%m%d")) is False:
        return False
    return _KR_CONTINUOUS_OPEN <= local.time() < _KR_CONTINUOUS_CLOSE


def is_expired(expires_at_iso: str, now: datetime | None = None) -> bool:
    """Return True if the ISO-8601 timestamp is in the past relative to ``now`` (default utc_now()).

    ``now`` is injectable for deterministic callers (order_tick passes its effective_now so a
    per-tick expiry check matches the loop's clock, not wall-time). Default (now=None) preserves
    the original wall-clock behavior (loader intake).

    Fail-safe in BOTH failure modes (a live order_tick caller compares against an aware clock, and
    an unhandled raise here would crash order_tick AFTER the protective-SELL pass — killing the
    loop and freezing trailing stops; Codex safety audit CRITICAL):
      - unparseable string → True (treat as expired = entry blocked, never crashes)
      - naive ISO (no offset, e.g. "2026-05-29T20:00:00") → interpreted as UTC so the aware-vs-naive
        comparison never raises TypeError. The reference clock is likewise coerced to aware.
      - any other ValueError/TypeError → True (expired). Expiry only gates ENTRY, so a conservative
        "expired" verdict is always the safe direction; it never blocks exits.
    """
    try:
        exp = datetime.fromisoformat(expires_at_iso.replace("Z", "+00:00"))
        if exp.tzinfo is None:
            exp = exp.replace(tzinfo=UTC)
        ref = now if now is not None else utc_now()
        if ref.tzinfo is None:
            ref = ref.replace(tzinfo=UTC)
        return ref > exp
    except (ValueError, TypeError):
        return True


def candidate_expires_at(trading_date: str, hours_from_open: float = 7.0) -> str:
    """Return an ISO-8601 expiry string for a candidate file.

    Default: expire 7 hours after UTC midnight of trading_date, which
    roughly covers a full US/KR trading day. Callers should override for
    their specific market.
    """
    base = datetime.strptime(trading_date, "%Y-%m-%d").replace(tzinfo=UTC)
    exp = base + timedelta(hours=hours_from_open)
    return exp.isoformat()


def parse_iso_or_none(ts: object) -> datetime | None:
    """ISO8601 문자열 → aware datetime (관대 파서 — O-6: 3중 재구현 통일 SSOT).

    'Z' suffix 허용 · naive = UTC 간주(영속 타임스탬프는 전부 utc_now_iso()=aware 라 실무 no-op —
    corrupt naive 입력이 aware 비교에서 TypeError 로 터지던 latent 만 봉합). 비문자/빈/파싱 실패 =
    None(정직 degrade — 호출부가 스킵/폐기 판단). 소비처: surface_export(_parse_iso alias)·
    scenario_queue 쿨다운 prune·scan_orchestrator now 파싱.
    """
    if not isinstance(ts, str) or not ts:
        return None
    raw = ts.strip()
    if raw.endswith("Z"):
        raw = raw[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(raw)
    except ValueError:
        return None
    return dt if dt.tzinfo is not None else dt.replace(tzinfo=UTC)
