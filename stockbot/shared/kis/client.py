"""KIS read-only REST client (Phase 5D-1, query only — never submits orders).

Wraps the authenticated GET/POST plumbing shared by every KIS read call:
  - attach Bearer token (refreshing on KIS token-expiry codes) + appkey/appsecret/tr_id
  - normalize the KIS envelope: success is rt_cd == "0"; anything else raises
    KisApiError carrying only the diagnostic codes (rt_cd/msg_cd), never secrets
  - retry on KIS rate-limit (EGW00201) with exponential backoff (sleep injected)

5D-1 exposes balance inquiry and the low-level `query()` used by the data feed.
Order submission lives in kis_order_client (above the shared transport); this
client has NO order path by construction.

Field names were verified against the live paper API, not assumed (principle A):
balance output1 uses pdno/hldg_qty/pchs_avg_pric/prpr.
"""
from __future__ import annotations

import logging
import time
from collections.abc import Callable

import httpx

from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.config import KisConfig
from stockbot.shared.kis.order_records import (
    AccountCash,
    Holding,
    OrderExecution,
    parse_account_cash,
    parse_account_equity,
    parse_balance_holdings,
    parse_order_execution,
)
from stockbot.shared.kis.rate_limiter import KisRateLimiter

# KisApiError is re-exported here for back-compat (callers import it from kis_client).
from stockbot.shared.kis.transport import KisApiError, KisTransport

__all__ = ["Holding", "KisApiError", "KisReadOnlyClient"]

logger = logging.getLogger(__name__)

_BALANCE_PATH = "/uapi/domestic-stock/v1/trading/inquire-balance"
_DAILY_CCLD_PATH = "/uapi/domestic-stock/v1/trading/inquire-daily-ccld"


class KisReadOnlyClient:
    """Authenticated KIS reads. Holds no mutable trading state and no order path."""

    def __init__(
        self,
        config: KisConfig,
        token_manager: KisTokenManager,
        http: httpx.Client,
        *,
        sleep_fn: Callable[[float], None] = time.sleep,
        max_retries: int = 2,
        backoff_base_sec: float = 0.5,
        rate_limiter: KisRateLimiter | None = None,
    ) -> None:
        self._transport = KisTransport(
            config, token_manager, http,
            sleep_fn=sleep_fn, max_retries=max_retries, backoff_base_sec=backoff_base_sec,
            rate_limiter=rate_limiter,
        )
        self._config = config

    @property
    def config(self) -> KisConfig:
        """Read-only access to the connection config (e.g. for the feed's TR_IDs)."""
        return self._config

    # -- low-level --------------------------------------------------------------

    def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
        """GET a KIS read endpoint, returning the parsed envelope on rt_cd==0."""
        return self._transport.request("GET", path, tr_id=tr_id, params=params)

    # -- balance ----------------------------------------------------------------

    def _balance_payload(self) -> dict:
        """GET the raw inquire-balance envelope (output1 holdings + output2 account summary).

        Pagination (CTX_AREA_FK100/NK100) is not followed in 5D-1; a paper book large enough to
        paginate is not expected. If that changes, follow the NK100 cursor here.
        """
        params = {
            "CANO": self._config.account_no,
            "ACNT_PRDT_CD": self._config.account_pd,
            "AFHR_FLPR_YN": "N",
            "OFL_YN": "",
            "INQR_DVSN": "02",
            "UNPR_DVSN": "01",
            "FUND_STTL_ICLD_YN": "N",
            "FNCG_AMT_AUTO_RDPT_YN": "N",
            "PRCS_DVSN": "01",
            "CTX_AREA_FK100": "",
            "CTX_AREA_NK100": "",
        }
        return self.query(
            tr_id=self._config.tr_ids.balance, path=_BALANCE_PATH, params=params
        )

    def get_balance(self) -> list[Holding]:
        """Return non-zero holdings from the paper balance (single page, output1)."""
        return parse_balance_holdings(self._balance_payload())

    def get_order_execution(
        self, order_no: str, trading_date: str, symbol: str
    ) -> OrderExecution | None:
        """Query one exact ODNO execution row (prod); absence is UNKNOWN, never zero-fill."""
        day = trading_date.replace("-", "")
        payload = self.query(
            tr_id=self._config.tr_ids.daily_ccld,
            path=_DAILY_CCLD_PATH,
            params={
                "CANO": self._config.account_no,
                "ACNT_PRDT_CD": self._config.account_pd,
                "INQR_STRT_DT": day,
                "INQR_END_DT": day,
                "SLL_BUY_DVSN_CD": "02",
                "PDNO": symbol,
                "CCLD_DVSN": "00",
                "INQR_DVSN": "00",
                "INQR_DVSN_3": "00",
                "ORD_GNO_BRNO": "",
                "ODNO": order_no,
                "INQR_DVSN_1": "",
                "CTX_AREA_FK100": "",
                "CTX_AREA_NK100": "",
                "EXCG_ID_DVSN_CD": "KRX",
            },
        )
        return parse_order_execution(payload, order_no)

    def get_balance_and_equity(
        self,
    ) -> tuple[list[Holding], float | None, AccountCash | None]:
        """Return (holdings, total account equity, cash) from ONE inquire-balance call.

        ``equity`` is ``output2``'s ``tot_evlu_amt`` (총평가금액), the denominator the daily-loss
        MTM gate + the sizer need; ``None`` when the account summary is absent/unparseable (the
        caller then falls back to its injected equity — the gate degrades to inert, never crashes).
        ``cash`` (A4) is the :class:`AccountCash` deposit/settlement view parsed from the SAME
        output2[0] (``None`` when absent/unparseable) — the cash-accounting foundation, observed by
        the caller; it does NOT yet gate sizing (see ``AccountCash`` for the ord_psbl_cash follow-up).
        Reads ALL from one envelope so equity + cash + holdings are consistent for the same poll.
        """
        payload = self._balance_payload()
        return (
            parse_balance_holdings(payload),
            parse_account_equity(payload),
            parse_account_cash(payload),
        )
