"""Live KIS 외국계 순매수 추세 provider — frgnmem-pchs-trend (FHKST644400C0).

Implements the `ForeignMemberProvider` seam (signal_enrichment) over the discord read-only KIS
quote stack (kis_quote_feed.build_quote_client). Per scout-passing symbol it fetches the 외국계
순매수 시계열 → list[ForeignMemberSample] so the funnel can attach the FOREIGN_MEMBER_ACCUMULATION/
_DISTRIBUTION soft tag (foreign_member_trend.py).

probe-verified response (paper read-only, rt_cd=0, 장중 2026-06-08) — TR ``FHKST644400C0``,
``/uapi/domestic-stock/v1/quotations/frgnmem-pchs-trend``:
  output = LIST newest→oldest (장중 분~십분 단위 시계열). Values are STRINGS. Verified keys used here:
    frgn_ntby_qty_icdc = 외국계 순매수 증감 (signed; the V2 thesis's core delta).
    glob_ntby_qty      = 외국계 당일 누적 순매수 수량.
    bsop_hour          = HHMMSS sample 시각.
  (frgn_shnu_vol / frgn_seln_vol / stck_prpr / acml_vol 도 응답에 있으나 추세 신호는 icdc + 누적만
   사용 — dead 필드를 싣지 않는다, 원칙 D.) ⚠️ 애프터아워엔 rt_cd=0이나 output empty(장중 전용,
   VKOSPI/VI 선례) → samples 0 → None(honest, fail-soft).

Design (kis_broker_provider 동형):
  - market_div='J' (KRX), FID_INPUT_ISCD_2='99999' (외국계 전체, V2 parity). One ``query`` per symbol.
  - **fail-soft per symbol**: KisApiError / KisAuthError (first-token issuance) → None (logged).
    foreign-member tags are SOFT enrichment (family_scores={}); one bad symbol
    must not abort the scan. Non-KIS exceptions propagate (wiring bugs surface).
  - honest-None: empty/non-list output (애프터아워 or schema drift) → None.
  - intraday cadence (외국계 추세는 장중 갱신) → NOT cached across the scan; one fetch per
    scout-passing symbol per scan (top-N cap shares the intraday/OBI/broker quota in scan_orchestrator).
  - systemic-failure backstop (KisBrokerFlowProvider 동형): ≥1 attempt AND none usable → had_systemic
    _failure True, so an all-empty scan (KIS outage OR every symbol after-hours/drift) isn't read as
    "no accumulation anywhere".

v3_discord MUST NOT import v3_trader — the read-only client comes from engine/shared/kis via
kis_quote_feed. Credentials = KIS_APP_KEY/SECRET (account-less; KisQuoteOnlyConfig has no account field).
"""
from __future__ import annotations

from stockbot.markets.kr.feed.kis_minute_records import _to_float
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.foreign_member_trend import ForeignMemberSample

log = get_logger(__name__)

# probe-verified path/TR (FHKST644400C0, KRX 'J').
_TREND_PATH = "/uapi/domestic-stock/v1/quotations/frgnmem-pchs-trend"
_MARKET_DIV = "J"
_TR_TREND = "FHKST644400C0"
_FID_ISCD_2_ALL = "99999"  # 외국계 전체 (V2 FID_INPUT_ISCD_2)
_MAX_SAMPLES = 30          # 응답 100건 중 최근 N만(추세 측정엔 충분; recent_n=5 소비)


def _parse_samples(payload: dict) -> list[ForeignMemberSample]:
    """KIS frgnmem-pchs-trend envelope → newest→oldest list[ForeignMemberSample].

    output is a LIST (KIS does not paginate this TR within a scan). Empty/non-list (애프터아워 or
    schema drift) → [] so the caller returns honest-None. Non-dict rows are skipped.
    """
    rows = payload.get("output")
    if not isinstance(rows, list) or not rows:
        return []
    out: list[ForeignMemberSample] = []
    for row in rows[:_MAX_SAMPLES]:
        if not isinstance(row, dict):
            continue
        # frgn_ntby_qty_icdc is the CORE measurement field — if it is missing/non-numeric (schema
        # drift / field rename) DROP the row rather than coerce to 0.0. Coercing would turn a data
        # outage into a silent "no accumulation" neutral (and keep had_systemic_failure False, hiding
        # the drift). A genuine zero delta parses as 0.0 (kept); only None means absent (Codex MAJOR,
        # 동류 = market_breadth concentration fail-open). glob_ntby_qty stays optional (None allowed).
        icdc = _to_float(row.get("frgn_ntby_qty_icdc"))
        if icdc is None:
            continue
        out.append(
            ForeignMemberSample(
                time=str(row.get("bsop_hour") or ""),
                foreign_net_icdc=icdc,
                cumulative_net_qty=_to_float(row.get("glob_ntby_qty")),
            )
        )
    return out


class KisForeignMemberProvider:
    """ForeignMemberProvider over the live KIS quote feed (per-symbol 외국계 추세 시계열)."""

    name = "kis_foreign_member"
    capabilities = frozenset({"foreign_member"})

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        market_div: str = _MARKET_DIV,
    ) -> None:
        self._client = client
        self._market_div = market_div
        # Systemic-failure detector (honesty back-stop). Trips on BOTH a total KIS outage (every
        # fetch errored) AND an all-empty result (every fetch rt_cd=0 but output empty — after-hours
        # or schema drift) so a no-tag scan isn't read as "no accumulation" (KisBrokerFlowProvider 동형).
        self._attempts = 0
        self._error_count = 0
        self._unusable_count = 0

    @property
    def had_systemic_failure(self) -> bool:
        """True iff ≥1 symbol was attempted AND NONE yielded usable samples."""
        return self._attempts > 0 and (self._error_count + self._unusable_count) == self._attempts

    @property
    def failure_summary(self) -> str:
        """Concise '<errors+unusable>/<attempts>' for a loud operator alert (no secrets)."""
        return f"{self._error_count + self._unusable_count}/{self._attempts}"

    def get_foreign_member_samples(self, symbol: str) -> list[ForeignMemberSample] | None:
        """외국계 순매수 추세 시계열(newest→oldest) for ``symbol``, or None on a soft failure.

        Returns None when the KIS call fails (logged) or the envelope is empty/unusable (after-hours
        or schema drift) — both leave the symbol's foreign-member tag omitted rather than aborting the
        scan. Non-KIS exceptions propagate.
        """
        self._attempts += 1
        try:
            payload = self._client.query(
                tr_id=_TR_TREND,
                path=_TREND_PATH,
                params={
                    "FID_COND_MRKT_DIV_CODE": self._market_div,
                    "FID_INPUT_ISCD": symbol,
                    "FID_INPUT_ISCD_2": _FID_ISCD_2_ALL,
                },
            )
        except (KisApiError, KisAuthError) as exc:
            self._error_count += 1
            log.warning("frgnmem fetch failed for %s: %s", symbol, exc)
            return None
        samples = _parse_samples(payload)
        if not samples:
            # rt_cd=0 but empty/unusable: count it so an all-empty scan (after-hours/outage/drift)
            # trips the systemic-failure honesty back-stop.
            self._unusable_count += 1
            log.debug("no usable frgnmem samples for %s (empty/after-hours envelope)", symbol)
            return None
        return samples


__all__ = ["KisForeignMemberProvider"]
