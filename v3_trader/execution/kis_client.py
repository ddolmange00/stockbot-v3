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
from dataclasses import dataclass

import httpx

from v3_trader.execution.kis_auth import KisTokenManager
from v3_trader.execution.kis_config import KisConfig

# KisApiError is re-exported here for back-compat (callers import it from kis_client).
from v3_trader.execution.kis_transport import KisApiError, KisTransport

__all__ = ["Holding", "KisApiError", "KisReadOnlyClient"]

logger = logging.getLogger(__name__)

_BALANCE_PATH = "/uapi/domestic-stock/v1/trading/inquire-balance"


@dataclass(frozen=True)
class Holding:
    """One held position from the paper balance (read-only view)."""

    symbol: str
    qty: int
    avg_price: float
    current_price: float | None


def _to_float(value: object) -> float | None:
    if value is None:
        return None
    s = str(value).replace(",", "").strip()
    if not s:
        return None
    try:
        return float(s)
    except ValueError:
        return None


def _to_int(value: object) -> int:
    f = _to_float(value)
    return int(f) if f is not None else 0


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
    ) -> None:
        self._transport = KisTransport(
            config, token_manager, http,
            sleep_fn=sleep_fn, max_retries=max_retries, backoff_base_sec=backoff_base_sec,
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

    def get_balance(self) -> list[Holding]:
        """Return non-zero holdings from the paper balance (single page).

        Pagination (CTX_AREA_FK100/NK100) is not followed in 5D-1; a paper book
        large enough to paginate is not expected. If that changes, follow the
        NK100 cursor here.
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
        payload = self.query(
            tr_id=self._config.tr_ids.balance, path=_BALANCE_PATH, params=params
        )
        rows = payload.get("output1") or []
        holdings: list[Holding] = []
        for row in rows:
            if not isinstance(row, dict):
                continue
            qty = _to_int(row.get("hldg_qty"))
            if qty <= 0:
                continue
            symbol = str(row.get("pdno", "")).strip()
            if not symbol:
                continue
            avg = _to_float(row.get("pchs_avg_pric")) or 0.0
            holdings.append(
                Holding(
                    symbol=symbol,
                    qty=qty,
                    avg_price=avg,
                    current_price=_to_float(row.get("prpr")),
                )
            )
        return holdings
