"""Live KIS intraday-bars provider for the scanner (SCAN-6 슬라이스4).

Implements the `IntradayBarsProvider` seam (signal_enrichment) over the discord
read-only KIS quote stack (kis_quote_feed, UN 통합시세). It supplies today's 1-minute
bars per scout-passing symbol so the funnel can attach ORB/VWAP soft tags.

Design:
  - `get_intraday_bars(symbol)` anchors at the current KST time-of-day and pages back to
    the session open ("090000"), returning chronological MinuteBars. The KIS time-chart
    serves the current trading day only (no date param), so there is no trading_date arg.
  - **fail-soft per symbol**: a single symbol's KIS error (KisApiError) is logged and
    yields None — intraday tags are SOFT enrichment (family_scores={}), so one bad
    symbol must not abort the whole scan (news_velocity fail-soft 동형). A None just omits
    that symbol's intraday tag. Non-KIS exceptions propagate (wiring bugs surface).
  - `now_fn` injected for deterministic anchors under test (no hidden clock).
  - capabilities advertise CAP_MINUTE_BARS for the ScanProfile gate.

The quote client is built once (one token issuance per scan, within KIS limits) and shared
across symbols. Credentials = KIS_APP_KEY/SECRET (account-less — the KisQuoteOnlyConfig
has no account field so order/balance is structurally impossible here).
"""
from __future__ import annotations

from collections.abc import Callable, Sequence
from datetime import datetime

from trade.observe.market_data.kis_minute_records import MinuteBar, confirmed_minute_bars
from trade.observe.providers.kis_quote_feed import fetch_intraday_minute_bars
from trade.observe.scan_profile import CAP_MINUTE_BARS
from trade.shared.kis.auth import KisAuthError
from trade.shared.kis.client import KisApiError, KisReadOnlyClient
from trade.shared.market_session import KST
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import utc_now

log = get_logger(__name__)

_KST = KST  # canonical tz SSOT(market_session.py) — 리터럴 재선언 금지
_SESSION_OPEN_HHMMSS = "090000"  # page back to the regular-session open


class KisIntradayBarsProvider:
    """IntradayBarsProvider over the live KIS UN quote feed (per-symbol today minute bars)."""

    name = "kis_quote_un"
    capabilities = frozenset({CAP_MINUTE_BARS})

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        market: str = "KR",
        market_div: str = "UN",
        now_fn: Callable[[], datetime] = utc_now,
    ) -> None:
        self._client = client
        self._market = market
        self._market_div = market_div
        self._now_fn = now_fn
        # Systemic-failure detector (honesty back-stop to the assembly auth probe). A token-only
        # probe confirms auth but NOT the minute-bars capability — an app key that can issue a token
        # yet lacks the minute endpoint (or a KIS outage starting mid-scan) errors EVERY symbol while
        # each per-symbol catch returns None (slice4 fail-soft), which would silently produce an
        # intraday_hot file that "found nothing". We count attempts vs caught errors so the caller
        # can tell "all symbols genuinely empty" (no errors) from "all symbols errored" (systemic).
        self._attempts = 0
        self._error_count = 0

    @property
    def client(self) -> KisReadOnlyClient:
        """The shared read-only quote client (already auth-probed at assembly).

        Exposed so a sibling intraday provider (e.g. the order-book/OBI provider) can REUSE the
        same authenticated client instead of issuing a second token — INTRADAY_HOT builds this
        first, so the order-book provider rides its probed token (no second failure point that
        could abort the whole scan; the OBI assembly is additive, not its own auth gate)."""
        return self._client

    @property
    def had_systemic_failure(self) -> bool:
        """True iff ≥1 symbol was attempted AND every attempt raised a KIS error.

        An empty bar series (no intraday prints) is a SUCCESS, not an error, so a scan where
        every symbol legitimately had no bars does NOT trip this — only a scan where every
        single fetch errored (auth/API), which means the minute-bars capability is dead.
        """
        return self._attempts > 0 and self._error_count == self._attempts

    @property
    def failure_summary(self) -> str:
        """Concise '<errors>/<attempts>' for a loud operator alert (no secrets)."""
        return f"{self._error_count}/{self._attempts}"

    def get_intraday_bars(self, symbol: str) -> Sequence[MinuteBar] | None:
        """Today's 1-minute bars for ``symbol`` (chronological), or None on a soft failure.

        Anchors at the current KST time and pages back to 09:00. Returns None when the KIS
        call fails (logged) or when no bars come back — both leave the symbol's intraday tag
        omitted rather than aborting the scan.
        """
        fetched_at = self._now_fn()
        anchor = fetched_at.astimezone(_KST).strftime("%H%M%S")
        self._attempts += 1
        try:
            bars = fetch_intraday_minute_bars(
                self._client,
                symbol,
                anchor_hhmmss=anchor,
                stop_at_hhmmss=_SESSION_OPEN_HHMMSS,
                market_div=self._market_div,
                market=self._market,
            )
        except (KisApiError, KisAuthError) as exc:
            self._error_count += 1
            # Soft enrichment: one symbol's KIS failure must not kill the scan. The first
            # scout-passing symbol can trigger token issuance, which raises KisAuthError (not
            # KisApiError) on a token transport/non-200/JSON failure — catch it too, otherwise a
            # transient auth failure would abort the whole scan and lose the completed daily
            # candidate file. A global auth outage just omits intraday tags for every symbol
            # (each logged); non-KIS exceptions still propagate (wiring bugs surface). news_velocity 동형.
            log.warning("intraday bars fetch failed for %s: %s", symbol, exc)
            return None
        bars = confirmed_minute_bars(bars, fetched_at=fetched_at, market=self._market)
        if not bars:
            # Empty after pagination: either the symbol genuinely had no intraday prints, or the
            # series was truncated/dropped. Log (attributable, DEBUG — common and low-stakes since
            # intraday tags are unweighted soft enrichment) so a systemic "every symbol empty"
            # pattern is visible rather than silently omitting the tag.
            log.debug("no intraday bars for %s (empty series after pagination)", symbol)
            return None
        return bars


__all__ = ["KisIntradayBarsProvider"]
