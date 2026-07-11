"""Live KIS 신용잔고(credit balance) provider — daily-credit-balance (FHPST04760000).

Implements the `CreditBalanceProvider` seam (signal_enrichment) over the discord read-only
KIS quote stack (kis_quote_feed.build_quote_client). Per scout-passing symbol it fetches the
daily credit-balance series and yields an ascending (oldest→newest) ``CreditBalanceDay``
sequence so the funnel can attach the 신용잔고 급감 soft tag (credit_balance.py).

probe-verified response (paper read-only, rt_cd=0) — TR ``FHPST04760000``,
``/uapi/domestic-stock/v1/quotations/daily-credit-balance``:
  output = LIST of daily rows, **most-recent-first** (~30 rows), values are STRINGS. Verified
  keys used here:
    deal_date            = 거래일 (YYYYMMDD)
    whol_loan_gvrt       = 융자 잔고율 (margin balance RATIO) — the per-day balance magnitude.
  ⚠️ We use the balance RATIO (whol_loan_gvrt), NOT V2's absolute balance amount
  (whol_loan_rmnd_amt). That absolute field is NOT in this endpoint's probe-verified field set,
  so using it would violate 원칙 A (no unverified field). whol_loan_gvrt is probe-verified and
  directionally tracks the V2 thesis (잔고율 급감 ↔ deleveraging relieved), but its drop% is a
  faithful PROXY, not numerically identical to the absolute-amount drop% (denominator =
  시총/상장주식수 mixes in). credit_balance.py documents this; Track2 measures it as a
  'credit balance RATIO drop' cohort (no absolute-amount over-claim). compute_credit_balance_signal
  only looks at sign + relative size within one series, so the unit choice is internally consistent.

Design (kis_fundamentals / kis_order_book_provider 동형):
  - market_div='J' (KRX). One ``query`` per symbol (single list response, no pagination).
  - **fail-soft per symbol**: KisApiError / KisAuthError (first-token issuance) → None (logged).
    Credit-balance tags are SOFT enrichment (family_scores={}), so one
    bad symbol must not abort the scan. Non-KIS exceptions propagate (wiring bugs surface).
  - honest-None on a malformed envelope: missing/non-list output, or fewer than 2 parseable
    rows → None (compute_credit_balance_signal would None-gate anyway; no fabricated series).
  - 거래일 캐시 per-symbol: 신용잔고는 daily cadence (intra-day 불변) → scan 1회 fetch 재사용.

Credentials come from discord.env (KIS_APP_KEY/SECRET, account-less — DiscordEnvGuard blocks
KIS_ACCOUNT_NO so order/balance is structurally impossible). v3_discord MUST NOT import
v3_trader — the read-only client comes from engine/shared/kis via kis_quote_feed.
"""
from __future__ import annotations

from trade.observe.market_data.kis_minute_records import _to_float
from trade.shared.kis.auth import KisAuthError
from trade.shared.kis.client import KisApiError, KisReadOnlyClient
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.flow_signals.credit_balance import CreditBalanceDay

log = get_logger(__name__)

# probe-verified path/params (FHPST04760000, KRX 'J', FID_COND_SCR_DIV_CODE 20476).
_CREDIT_PATH = "/uapi/domestic-stock/v1/quotations/daily-credit-balance"
_MARKET_DIV = "J"
_SCR_DIV = "20476"
# probe-verified TR id (not yet a named TrIds field — pass directly, like the live probe).
_TR_CREDIT = "FHPST04760000"


def _parse_days(payload: dict, trading_date: str) -> list[CreditBalanceDay] | None:
    """KIS daily-credit-balance envelope → ascending CreditBalanceDay list, or None.

    output is most-recent-first; we parse whol_loan_gvrt (잔고율, string) per row, drop rows
    whose ratio is missing/non-numeric, then REVERSE to ascending (oldest→newest) to match the
    pure function's contract. Fewer than 2 usable rows → None (drop% needs a prior day).

    F 등록부 항목 'D' (date-cap): rows dated AFTER ``trading_date`` are dropped so a dormant / replay
    run (trading_date in the past) cannot attach future-dated credit rows (look-ahead). A LIVE scan
    (trading_date == today) is unaffected — today's row passes (``==``) and all past rows are kept.
    An empty/malformed deal_date is not future-comparable → kept (existing behavior preserved).
    """
    rows = payload.get("output")
    if not isinstance(rows, list) or not rows:
        return None
    cap = trading_date.replace("-", "")
    apply_cap = len(cap) == 8 and cap.isdigit()
    parsed: list[CreditBalanceDay] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("deal_date") or "")
        if apply_cap and len(date) == 8 and date.isdigit() and date > cap:
            continue  # future-dated vs scan trading_date → look-ahead, drop
        bal = _to_float(row.get("whol_loan_gvrt"))
        if bal is None:
            continue
        parsed.append(CreditBalanceDay(date=date, balance=bal))
    if len(parsed) < 2:
        return None
    parsed.reverse()  # most-recent-first → ascending (oldest→newest)
    return parsed


class KisCreditBalanceProvider:
    """CreditBalanceProvider over the live KIS quote feed (per-symbol daily credit-balance series).

    client = engine/shared/kis KisReadOnlyClient(quote 키, 계좌·주문 무관). 거래일 캐시(daily cadence)."""

    name = "kis_credit_balance"
    capabilities = frozenset({"credit_balance"})

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        market_div: str = _MARKET_DIV,
    ) -> None:
        self._client = client
        self._market_div = market_div
        self._cache: dict[str, list[CreditBalanceDay] | None] = {}
        # Systemic-failure detector (honesty back-stop). Two silent-death paths must both trip it
        # (Codex MAJOR): (1) every fetch raises a KIS error (auth/endpoint outage), AND
        # (2) every fetch returns rt_cd=0 but an UNPARSEABLE envelope — i.e. a field rename /
        # schema drift (whol_loan_gvrt gone) that yields None for every symbol would otherwise look
        # like "no credit tags" with error_count=0. We count BOTH error and parse-failure attempts
        # and trip when EVERY attempt failed one way or the other (none yielded a usable series).
        self._attempts = 0
        self._error_count = 0
        self._unusable_count = 0

    @property
    def had_systemic_failure(self) -> bool:
        """True iff ≥1 symbol was attempted AND NONE yielded a usable series.

        Covers both a total KIS outage (every fetch errored) and a schema drift (every fetch
        returned rt_cd=0 but unparseable) — either way the capability is dead, not "all neutral".
        """
        return self._attempts > 0 and (self._error_count + self._unusable_count) == self._attempts

    @property
    def failure_summary(self) -> str:
        """Concise '<errors+unusable>/<attempts>' for a loud operator alert (no secrets)."""
        return f"{self._error_count + self._unusable_count}/{self._attempts}"

    def get_credit_balances(
        self, symbol: str, trading_date: str
    ) -> list[CreditBalanceDay] | None:
        """Ascending daily credit-balance series for ``symbol``, or None on soft failure.

        ⚠️ LIVE-ONLY (Codex MINOR — look-ahead): trading_date is part of the seam signature
        (uniform with supply/short providers) but is NOT applied to the fetch — the endpoint is
        called with FID_INPUT_DATE_1="" so it returns the most-recent 30 rows as of NOW, ignoring
        trading_date. That is correct for a live scan (trading_date == today) but means re-running
        with a PAST trading_date would attach today's series to a past date = look-ahead. This
        provider is for live scanning only; a point-in-time backtest needs a date-anchored fetch.
        """
        if symbol in self._cache:
            return self._cache[symbol]
        self._attempts += 1
        try:
            payload = self._client.query(
                tr_id=_TR_CREDIT,
                path=_CREDIT_PATH,
                params={
                    "FID_COND_MRKT_DIV_CODE": self._market_div,
                    "FID_COND_SCR_DIV_CODE": _SCR_DIV,
                    "FID_INPUT_ISCD": symbol,
                    "FID_INPUT_DATE_1": "",  # 빈값 = 최근 30건(probe 확정)
                },
            )
        except (KisApiError, KisAuthError) as exc:
            self._error_count += 1
            # Soft enrichment: one symbol's KIS failure must not kill the scan. The first
            # scout-passing symbol can trigger token issuance, which raises KisAuthError (not
            # KisApiError) on a token transport failure — catch it too. Non-KIS exceptions
            # propagate (wiring bugs surface).
            log.warning("credit-balance fetch failed for %s: %s", symbol, exc)
            self._cache[symbol] = None
            return None
        days = _parse_days(payload, trading_date)
        if days is None:
            # rt_cd=0 but unusable envelope: count it so all-unparseable (schema drift) trips the
            # systemic-failure honesty back-stop (distinct from a genuine empty/short series). Note
            # a legitimately too-short (<2 rows) series also lands here — acceptable: if EVERY
            # symbol is sub-2-rows the endpoint is effectively not serving credit history either.
            self._unusable_count += 1
            log.debug("no usable credit balance for %s (unparseable/short envelope)", symbol)
        self._cache[symbol] = days
        return days


__all__ = ["KisCreditBalanceProvider"]
