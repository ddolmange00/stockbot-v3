"""Live KIS 신용잔고(credit balance) provider — daily-credit-balance (FHPST04760000).

Implements the `CreditBalanceProvider` seam (signal_enrichment) over the discord read-only
KIS quote stack (kis_quote_feed.build_quote_client). Per scout-passing symbol it fetches the
daily credit-balance series and yields an ascending (oldest→newest) ``CreditBalanceDay``
sequence so the funnel can attach the 신용잔고 급감 soft tag (credit_balance.py).

**재probe 확정 (2026-08-02 · prod quote 키 · 005930 · ``FID_INPUT_DATE_1=20260731``)** — TR
``FHPST04760000``, ``/uapi/domestic-stock/v1/quotations/daily-credit-balance``:
  output = LIST of daily rows, **most-recent-first** (30 rows), values are STRINGS. 26개 키가
  실존하며 이 모듈이 쓰는 것은 아래와 같다::

      deal_date              거래일 (YYYYMMDD)
      whol_loan_rmnd_stcn    융자 잔고 **주식수**  ← 이 모듈이 쓰는 magnitude
      whol_loan_rmnd_rate    융자 **잔고율**(%)
      whol_loan_gvrt         융자 **공여율**(%)    ← 잔고가 아니다
      whol_loan_rmnd_amt     융자 잔고 **금액**(실존 — 구 주석의 "필드 없음"은 오류였다)

⚠️ **구 주석 정정(2026-08-02)**: 이전 버전은 ``whol_loan_gvrt`` 를 "융자 잔고율"이라 적고 잔고
magnitude 로 썼는데, 실측 산술이 그것을 반증한다::

    잔고율  21,607,489(rmnd_stcn) / 5,919,637,922(상장주식수) = 0.365% = whol_loan_rmnd_rate 0.36
    공여율   6,625,909(new_stcn)  /    65,555,523(acml_vol)    = 10.11% = whol_loan_gvrt      10.09
    (3일치 전부 일치 — 6.90/6.90 · 6.42/6.41)

즉 ``gvrt`` 는 **그날 신규 신용매수 / 거래량**(유량)이고 잔고(저량)가 아니다. 잔고율은
``rmnd_rate`` 다. 그래서 magnitude 를 **``whol_loan_rmnd_stcn``(잔고 주식수)** 로 교체했다.
금액(``rmnd_amt``)이 아니라 주식수를 쓰는 이유: 금액은 주가가 빠지기만 해도 줄어 "잔고 급감"이
가짜로 발화한다(급락일이 곧 매수 신호가 되는 역효과). 주식수는 가격과 무관한 순수 저량이다.
(금액 열은 단위 배수가 확정되지 않았다 — 리포트 계약 ``CreditBalanceRow`` 주석 참조.)

Design (kis_fundamentals / kis_order_book_provider 동형):
  - market_div='J' (KRX). One ``query`` per symbol (single list response, no pagination).
  - **fail-soft per symbol**: KisApiError / KisAuthError (first-token issuance) → None (logged).
    Credit-balance tags are SOFT enrichment (family_scores={}), so one
    bad symbol must not abort the scan. Non-KIS exceptions propagate (wiring bugs surface).
  - honest-None on a malformed envelope: missing/non-list output, or fewer than 2 parseable
    rows → None (compute_credit_balance_signal would None-gate anyway; no fabricated series).
  - 거래일 캐시 per-symbol: 신용잔고는 daily cadence (intra-day 불변) → scan 1회 fetch 재사용.

Credentials = KIS_APP_KEY/SECRET (account-less — the KisQuoteOnlyConfig has no account field
so order/balance is structurally impossible). v3_discord MUST NOT import
v3_trader — the read-only client comes from engine/shared/kis via kis_quote_feed.
"""
from __future__ import annotations

from stockbot.markets.kr.feed.kis_minute_records import _to_float
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.credit_balance import CreditBalanceDay

log = get_logger(__name__)

# probe-verified path/params (FHPST04760000, KRX 'J', FID_COND_SCR_DIV_CODE 20476).
_CREDIT_PATH = "/uapi/domestic-stock/v1/quotations/daily-credit-balance"
_MARKET_DIV = "J"
_SCR_DIV = "20476"
# probe-verified TR id (not yet a named TrIds field — pass directly, like the live probe).
_TR_CREDIT = "FHPST04760000"


def _parse_days(payload: dict, trading_date: str) -> list[CreditBalanceDay] | None:
    """KIS daily-credit-balance envelope → ascending CreditBalanceDay list, or None.

    output is most-recent-first; we parse whol_loan_rmnd_stcn (융자 잔고 주식수, string) per row,
    drop rows whose balance is missing/non-numeric, then REVERSE to ascending (oldest→newest) to
    match the pure function's contract. Fewer than 2 usable rows → None (drop% needs a prior day).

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
        bal = _to_float(row.get("whol_loan_rmnd_stcn"))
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
        # schema drift (whol_loan_rmnd_stcn gone) that yields None for every symbol would look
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
