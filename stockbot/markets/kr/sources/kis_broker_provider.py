"""Live KIS 거래원(회원사) provider — inquire-member (FHKST01010600).

Implements the `BrokerFlowProvider` seam (signal_enrichment) over the discord read-only KIS
quote stack (kis_quote_feed.build_quote_client). Per scout-passing symbol it fetches the
거래원 회원사 snapshot and yields a ``BrokerMemberSnapshot`` so the funnel can attach the
외국계 순매수 우위 soft tag (broker_flow.py).

probe-verified response (paper read-only, rt_cd=0, FULL 68-key dump) — TR ``FHKST01010600``,
``/uapi/domestic-stock/v1/quotations/inquire-member``:
  output = list-or-dict (single snapshot row). Values are STRINGS. Verified keys used here:
    glob_ntby_qty                 = 외국계 순매수 수량 (foreign net-buy).
    glob_total_shnu_qty           = 외국계 총 매수 수량.
    glob_total_seln_qty           = 외국계 총 매도 수량.
    {seln,shnu}_mbcr_name1..5      = 매도/매수 거래원명 (top-5 sell/buy brokers).
    {seln,shnu}_mbcr_glob_yn_1..5  = 매도/매수 거래원 외국계 여부 (Y/N flag).
    total_{seln,shnu}_qty1..5      = 거래원별 매도/매수 수량.
  We prefer the verified glob_* aggregates for the foreign net/buy/sell (the V2 thesis's exact
  quantity), and use {seln,shnu}_mbcr_glob_yn_N (authoritative per-broker foreign flag, both sides)
  for the foreign-broker count. Where a glob_yn flag is absent we fall back to V2's Korean-name
  keyword detector (`_is_foreign_broker_name`, ported verbatim from V2 kis_api._FOREIGN_BROKER_KEYWORDS).

Design (kis_order_book_provider 동형 — single-snapshot, no pagination):
  - market_div='J' (KRX). One ``query`` per symbol.
  - **fail-soft per symbol**: KisApiError / KisAuthError (first-token issuance) → None (logged).
    Broker-flow tags are SOFT enrichment (family_scores={}); one bad symbol
    must not abort the scan. Non-KIS exceptions propagate (wiring bugs surface).
  - honest-None: missing output / no parseable brokers AND no glob aggregate → None.
  - intraday cadence (회원사 누적은 장중 갱신) → NOT cached across the scan (unlike daily
    credit/fundamentals); one fetch per scout-passing symbol per scan.

v3_discord MUST NOT import v3_trader — the read-only client comes from engine/shared/kis via
kis_quote_feed. Credentials = KIS_APP_KEY/SECRET (account-less; KisQuoteOnlyConfig has no account field).
"""
from __future__ import annotations

from stockbot.markets.kr.feed.kis_minute_records import _to_float
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.broker_flow import BrokerMember, BrokerMemberSnapshot

log = get_logger(__name__)

# probe-verified path/TR (FHKST01010600, KRX 'J').
_MEMBER_PATH = "/uapi/domestic-stock/v1/quotations/inquire-member"
_MARKET_DIV = "J"
_TR_MEMBER = "FHKST01010600"
_TOP_N = 5  # KIS 회원사 top-5 (seln_mbcr_name1..5 / shnu_mbcr_name1..5)

# 외국계 식별 키워드 (KIS 회원사명) — V2 kis_api._FOREIGN_BROKER_KEYWORDS verbatim 포팅.
# verified seln_mbcr_glob_yn_N 플래그가 우선이고, 이 키워드는 플래그 부재 시 fallback.
_FOREIGN_BROKER_KEYWORDS = (
    "씨티", "CS", "크레디트", "모간", "JP", "골드만", "GOLDMAN",
    "메릴린치", "메릴", "MERRILL", "노무라", "다이와", "UBS",
    "HSBC", "BNP", "도이치", "DEUTSCHE", "맥쿼리", "MACQUARIE",
    "BOFA", "ML",
)


def _is_foreign_broker_name(name: str) -> bool:
    """V2 _is_foreign_broker_name 동형: 회원사명에 외국계 키워드 포함 여부(대소문자 무시)."""
    if not name:
        return False
    u = name.upper()
    return any(kw.upper() in u for kw in _FOREIGN_BROKER_KEYWORDS)


def _glob_yn(value: object) -> bool | None:
    """seln_mbcr_glob_yn_N 플래그 → bool. 'Y'→True, 'N'→False, 그 외/빈 → None(미제공)."""
    if value is None:
        return None
    s = str(value).strip().upper()
    if s == "Y":
        return True
    if s == "N":
        return False
    return None


def _parse_snapshot(payload: dict) -> BrokerMemberSnapshot | None:
    """KIS inquire-member envelope → BrokerMemberSnapshot, or None if unusable.

    output is a single snapshot row (KIS may wrap it in a 1-element list). Parses the verified
    glob_* aggregates (외국계 순매수/총매수/총매도) and the top-5 buy AND sell brokers (mbcr_name +
    per-broker total qty + glob_yn flag, with keyword fallback). Both sides carry the authoritative
    glob_yn (seln_mbcr_glob_yn_N / shnu_mbcr_glob_yn_N, full-probe verified); the keyword detector
    is used only when a flag is absent. Missing both members and glob aggregates → None (honest, no
    fabricated flow).
    """
    rows = payload.get("output")
    book = rows[0] if isinstance(rows, list) and rows else rows
    if not isinstance(book, dict):
        return None

    foreign_net = _to_float(book.get("glob_ntby_qty"))
    foreign_buy = _to_float(book.get("glob_total_shnu_qty"))
    foreign_sell = _to_float(book.get("glob_total_seln_qty"))

    members: list[BrokerMember] = []
    for i in range(1, _TOP_N + 1):
        # 매도 거래원: verified glob_yn 플래그 우선, 부재 시 키워드 fallback.
        sname = str(book.get(f"seln_mbcr_name{i}") or "").strip()
        if sname:
            flag = _glob_yn(book.get(f"seln_mbcr_glob_yn_{i}"))
            is_foreign = flag if flag is not None else _is_foreign_broker_name(sname)
            members.append(
                BrokerMember(
                    name=sname,
                    sell_qty=_to_float(book.get(f"total_seln_qty{i}")) or 0.0,
                    is_foreign=is_foreign,
                )
            )
        # 매수 거래원: verified shnu_mbcr_glob_yn_N 플래그 우선, 부재 시 키워드 fallback (매도측과 대칭).
        bname = str(book.get(f"shnu_mbcr_name{i}") or "").strip()
        if bname:
            bflag = _glob_yn(book.get(f"shnu_mbcr_glob_yn_{i}"))
            b_is_foreign = bflag if bflag is not None else _is_foreign_broker_name(bname)
            members.append(
                BrokerMember(
                    name=bname,
                    buy_qty=_to_float(book.get(f"total_shnu_qty{i}")) or 0.0,
                    is_foreign=b_is_foreign,
                )
            )

    if not members and foreign_net is None and foreign_buy is None and foreign_sell is None:
        return None  # 빈 스냅샷: 거래원도, 외국계 집계도 없음 → honest-None

    return BrokerMemberSnapshot(
        members=tuple(members),
        foreign_net_qty=foreign_net,
        foreign_buy_qty=foreign_buy,
        foreign_sell_qty=foreign_sell,
    )


class KisBrokerFlowProvider:
    """BrokerFlowProvider over the live KIS quote feed (per-symbol 거래원 회원사 snapshot)."""

    name = "kis_broker_flow"
    capabilities = frozenset({"broker_flow"})

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        market_div: str = _MARKET_DIV,
    ) -> None:
        self._client = client
        self._market_div = market_div
        # Systemic-failure detector (honesty back-stop). Trips on BOTH a total KIS outage (every
        # fetch errored) AND a schema drift (every fetch rt_cd=0 but unparseable — e.g. glob_* /
        # seln_mbcr_name renamed → None for every symbol) so a no-tag scan isn't read as "all
        # neutral" (Codex MAJOR, KisCreditBalanceProvider 동형).
        self._attempts = 0
        self._error_count = 0
        self._unusable_count = 0

    @property
    def had_systemic_failure(self) -> bool:
        """True iff ≥1 symbol was attempted AND NONE yielded a usable snapshot.

        Covers a total KIS outage (every fetch errored) and a schema drift (every fetch returned
        rt_cd=0 but unparseable) — either way the capability is dead, not "all neutral".
        """
        return self._attempts > 0 and (self._error_count + self._unusable_count) == self._attempts

    @property
    def failure_summary(self) -> str:
        """Concise '<errors+unusable>/<attempts>' for a loud operator alert (no secrets)."""
        return f"{self._error_count + self._unusable_count}/{self._attempts}"

    def get_broker_snapshot(self, symbol: str) -> BrokerMemberSnapshot | None:
        """거래원 외국계 snapshot for ``symbol``, or None on a soft failure.

        Returns None when the KIS call fails (logged) or the envelope is unusable — both leave
        the symbol's broker-flow tag omitted rather than aborting the scan. Non-KIS exceptions
        propagate.
        """
        self._attempts += 1
        try:
            payload = self._client.query(
                tr_id=_TR_MEMBER,
                path=_MEMBER_PATH,
                params={"FID_COND_MRKT_DIV_CODE": self._market_div, "FID_INPUT_ISCD": symbol},
            )
        except (KisApiError, KisAuthError) as exc:
            self._error_count += 1
            log.warning("broker-member fetch failed for %s: %s", symbol, exc)
            return None
        snapshot = _parse_snapshot(payload)
        if snapshot is None:
            # rt_cd=0 but unusable envelope: count it so all-unparseable (schema drift) trips the
            # systemic-failure honesty back-stop (distinct from a genuine empty snapshot).
            self._unusable_count += 1
            log.debug("no usable broker snapshot for %s (unparseable envelope)", symbol)
        return snapshot


__all__ = ["KisBrokerFlowProvider"]
