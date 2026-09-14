"""Live KIS order-book (호가) provider for the scanner (T4/AB-0002, "OFI" gate).

Implements the `OrderBookProvider` seam (signal_enrichment) over the discord read-only
KIS quote stack (kis_quote_feed.build_quote_client). It supplies a top-10 ``OrderBookSnapshot``
per scout-passing symbol so the funnel can attach OBI (order-book imbalance) soft tags.

probe-verified response (paper, rt_cd=0) — ``inquire-asking-price-exp-ccn``, TR ``FHKST01010200``:
  output1[0] (dict) holds, as STRINGS:
    bidp_rsqn1..10 = bid residual SIZES (잔량) per level L1-10.
    askp_rsqn1..10 = ask residual SIZES per level L1-10.
  (bidp1..10 / askp1..10 are the prices; OBI uses sizes only. icdc fields = per-level size
   change, reserved for a future signed-OFI — see order_book_imbalance docstring, deferred.)

Design (kis_intraday_provider.py 동형):
  - market_div='J' (KRX). The asking-price book is a single snapshot (no pagination), so
    one ``query`` per symbol — cheaper than the minute-bar paginator.
  - **fail-soft per symbol**: a single symbol's KIS error (KisApiError / KisAuthError on the
    first token issuance) is logged and yields None — OBI tags are SOFT enrichment
    (family_scores={}), so one bad symbol must not abort the scan. A None just omits that
    symbol's OBI tag. Non-KIS exceptions propagate (wiring bugs surface).
  - honest-None on a malformed envelope: missing output1 / non-dict row / a level whose size
    is missing or non-numeric makes ``_parse_snapshot`` drop that level → fewer than K levels →
    compute_obi returns None (no fabricated imbalance).
  - capabilities advertise CAP_ORDER_BOOK for the ScanProfile gate.
  - had_systemic_failure / failure_summary: honesty back-stop (every fetch errored = capability
    dead, not "no signal"), identical contract to KisIntradayBarsProvider.

The quote client is built once (one token issuance per scan) and shared across symbols.
Credentials = KIS_APP_KEY/SECRET (account-less — the KisQuoteOnlyConfig has no account field
so order/balance is structurally impossible here). v3_discord MUST NOT import
v3_trader — the read-only client comes from engine/shared/kis via kis_quote_feed.
"""
from __future__ import annotations

from stockbot.markets.kr.feed.kis_minute_records import _to_float
from stockbot.markets.kr.scan_profile import CAP_ORDER_BOOK
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.order_book_imbalance import OrderBookSnapshot

log = get_logger(__name__)

# probe-verified path/TR (FHKST01010200, KRX 'J'). stockbot.markets.kr.feed.kis_feed uses the same
# path; we live in v3_discord so we call it via the engine/shared/kis client (no v3_trader import).
_ORDERBOOK_PATH = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn"
_MARKET_DIV = "J"
_BOOK_DEPTH = 10  # KIS asking-price book is 10-deep (bidp_rsqn1..10 / askp_rsqn1..10)


def _parse_snapshot(payload: dict) -> OrderBookSnapshot | None:
    """KIS inquire-asking-price-exp-ccn envelope → OrderBookSnapshot, or None if unusable.

    output1 is a list whose first element is the book dict (trade.observe.feed.kis_feed parses the same
    shape: ``rows[0] if isinstance(rows, list) and rows else rows``). Sizes are strings →
    parsed defensively via the shared ``_to_float`` (comma-strip + None on non-numeric). A level
    whose bid OR ask size is missing/non-numeric is dropped (parallel truncation keeps the two
    sides aligned), so a partly-corrupt book yields fewer levels → compute_obi None-gates on K.
    """
    rows = payload.get("output1")
    book = rows[0] if isinstance(rows, list) and rows else rows
    if not isinstance(book, dict):
        return None
    bid_sizes: list[float] = []
    ask_sizes: list[float] = []
    for i in range(1, _BOOK_DEPTH + 1):
        bid = _to_float(book.get(f"bidp_rsqn{i}"))
        ask = _to_float(book.get(f"askp_rsqn{i}"))
        if bid is None or ask is None:
            break  # first unparseable level ends the (contiguous, top-down) book
        bid_sizes.append(bid)
        ask_sizes.append(ask)
    if not bid_sizes:
        return None  # no usable level at all — honest None (compute_obi would None anyway)
    return OrderBookSnapshot(bid_sizes=bid_sizes, ask_sizes=ask_sizes)


class KisOrderBookProvider:
    """OrderBookProvider over the live KIS quote feed (per-symbol top-10 호가 snapshot)."""

    name = "kis_order_book"
    capabilities = frozenset({CAP_ORDER_BOOK})

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        market_div: str = _MARKET_DIV,
    ) -> None:
        self._client = client
        self._market_div = market_div
        self._tr_book = client.config.tr_ids.orderbook
        # Systemic-failure detector (honesty back-stop): every per-symbol catch returns None, so
        # an auth/endpoint outage that errors EVERY symbol would silently look like "no OBI tags".
        # Count attempts vs caught errors so the caller can distinguish "all genuinely neutral"
        # (no errors) from "all errored" (capability dead) — KisIntradayBarsProvider 동형.
        self._attempts = 0
        self._error_count = 0

    @property
    def had_systemic_failure(self) -> bool:
        """True iff ≥1 symbol was attempted AND every attempt raised a KIS error.

        A neutral/None snapshot (book present but balanced, or genuinely thin) is a SUCCESS, not
        an error — only a scan where every single fetch errored (auth/API) trips this.
        """
        return self._attempts > 0 and self._error_count == self._attempts

    @property
    def failure_summary(self) -> str:
        """Concise '<errors>/<attempts>' for a loud operator alert (no secrets)."""
        return f"{self._error_count}/{self._attempts}"

    def get_order_book(self, symbol: str) -> OrderBookSnapshot | None:
        """Top-10 호가 잔량 snapshot for ``symbol``, or None on a soft failure.

        Returns None when the KIS call fails (logged) or the envelope is unusable — both leave
        the symbol's OBI tag omitted rather than aborting the scan. Non-KIS exceptions propagate.
        """
        self._attempts += 1
        try:
            payload = self._client.query(
                tr_id=self._tr_book,
                path=_ORDERBOOK_PATH,
                params={"FID_COND_MRKT_DIV_CODE": self._market_div, "FID_INPUT_ISCD": symbol},
            )
        except (KisApiError, KisAuthError) as exc:
            self._error_count += 1
            # Soft enrichment: one symbol's KIS failure must not kill the scan. The first
            # scout-passing symbol can trigger token issuance, which raises KisAuthError (not
            # KisApiError) on a token transport/non-200 failure — catch it too so a transient auth
            # failure doesn't abort the whole scan. A global auth outage just omits OBI tags for
            # every symbol (each logged); non-KIS exceptions still propagate (wiring bugs surface).
            log.warning("order-book fetch failed for %s: %s", symbol, exc)
            return None
        snapshot = _parse_snapshot(payload)
        if snapshot is None:
            # Malformed/empty envelope: not an exception, so not a systemic error — just omit the
            # tag (DEBUG, low-stakes since OBI tags are unweighted soft enrichment).
            log.debug("no usable order book for %s (unparseable envelope)", symbol)
        return snapshot


__all__ = ["KisOrderBookProvider"]
