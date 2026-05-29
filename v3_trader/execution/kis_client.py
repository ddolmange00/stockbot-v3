"""KIS read-only REST client (Phase 5D-1, query only — never submits orders).

Wraps the authenticated GET/POST plumbing shared by every KIS read call:
  - attach Bearer token (refreshing on KIS token-expiry codes) + appkey/appsecret/tr_id
  - normalize the KIS envelope: success is rt_cd == "0"; anything else raises
    KisApiError carrying only the diagnostic codes (rt_cd/msg_cd), never secrets
  - retry on KIS rate-limit (EGW00201) with exponential backoff (sleep injected)

5D-1 exposes balance inquiry and the low-level `query()` used by the data feed.
Order submission and pending-order→BrokerOrderView normalization are 5D-2.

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

logger = logging.getLogger(__name__)

# KIS msg_cd families (from KIS docs / V2 broker error handling).
_TOKEN_EXPIRED_CODES = frozenset({"EGW00121", "EGW00123"})
_RATE_LIMIT_CODES = frozenset({"EGW00201", "EGW00133"})

_BALANCE_PATH = "/uapi/domestic-stock/v1/trading/inquire-balance"


class KisApiError(Exception):
    """A KIS call failed. Carries only rt_cd/msg_cd/http — never token or secret."""

    def __init__(self, message: str, *, rt_cd: str | None = None,
                 msg_cd: str | None = None, http_status: int | None = None) -> None:
        super().__init__(message)
        self.rt_cd = rt_cd
        self.msg_cd = msg_cd
        self.http_status = http_status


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


def _safe_codes(resp: httpx.Response) -> tuple[str | None, str | None]:
    try:
        data = resp.json()
    except ValueError:
        return None, None
    if not isinstance(data, dict):
        return None, None
    return data.get("rt_cd"), data.get("msg_cd")


class KisReadOnlyClient:
    """Authenticated KIS reads. Holds no mutable trading state."""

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
        self._config = config
        self._tokens = token_manager
        self._http = http
        self._sleep = sleep_fn
        self._max_retries = max_retries
        self._backoff = backoff_base_sec

    @property
    def config(self) -> KisConfig:
        """Read-only access to the connection config (e.g. for the feed's TR_IDs)."""
        return self._config

    # -- low-level --------------------------------------------------------------

    def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
        """GET a KIS read endpoint, returning the parsed envelope on rt_cd==0."""
        return self._request("GET", path, tr_id=tr_id, params=params)

    def _headers(self, tr_id: str) -> dict[str, str]:
        return {
            "authorization": f"Bearer {self._tokens.token()}",
            "appkey": self._config.app_key,
            "appsecret": self._config.app_secret,
            "tr_id": tr_id,
            "custtype": "P",
            "content-type": "application/json; charset=utf-8",
        }

    def _request(self, method: str, path: str, *, tr_id: str,
                 params: dict[str, str] | None = None) -> dict:
        url = f"{self._config.base_url}{path}"
        last_err: KisApiError | None = None

        for attempt in range(self._max_retries + 1):
            force_token = False
            try:
                resp = self._http.request(
                    method, url, headers=self._headers(tr_id), params=params
                )
            except httpx.HTTPError as exc:
                last_err = KisApiError(f"transport error: {type(exc).__name__}")
                self._maybe_backoff(attempt)
                continue

            if resp.status_code == 200:
                try:
                    payload = resp.json()
                except ValueError as exc:
                    raise KisApiError("response was not JSON", http_status=200) from exc
                rt_cd = payload.get("rt_cd")
                if rt_cd == "0":
                    return payload
                msg_cd = payload.get("msg_cd")
                if msg_cd in _TOKEN_EXPIRED_CODES and attempt < self._max_retries:
                    force_token = True
                elif msg_cd in _RATE_LIMIT_CODES and attempt < self._max_retries:
                    pass  # fall through to backoff
                else:
                    raise KisApiError(
                        f"KIS rt_cd={rt_cd} msg_cd={msg_cd}", rt_cd=rt_cd, msg_cd=msg_cd
                    )
                last_err = KisApiError(
                    f"KIS rt_cd={rt_cd} msg_cd={msg_cd}", rt_cd=rt_cd, msg_cd=msg_cd
                )
            else:
                rt_cd, msg_cd = _safe_codes(resp)
                retryable = (
                    msg_cd in _RATE_LIMIT_CODES or msg_cd in _TOKEN_EXPIRED_CODES
                )
                if not (retryable and attempt < self._max_retries):
                    raise KisApiError(
                        f"KIS http {resp.status_code} msg_cd={msg_cd}",
                        rt_cd=rt_cd, msg_cd=msg_cd, http_status=resp.status_code,
                    )
                force_token = msg_cd in _TOKEN_EXPIRED_CODES
                last_err = KisApiError(
                    f"KIS http {resp.status_code} msg_cd={msg_cd}",
                    rt_cd=rt_cd, msg_cd=msg_cd, http_status=resp.status_code,
                )

            if force_token:
                self._tokens.token(force=True)
            self._maybe_backoff(attempt)

        raise last_err or KisApiError("request failed after retries")

    def _maybe_backoff(self, attempt: int) -> None:
        self._sleep(self._backoff * (2 ** attempt))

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
