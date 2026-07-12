"""KIS overseas screening TRs (U3 universe axes) — 조건검색 + 거래대금순위.

TR ids, paths, request params and response field names are VERBATIM from the official
``koreainvestment/open-trading-api`` samples (``us_flow/observe/research.md §5-A``) and
LIVE-verified 2026-07-12 read-only (research §5-F):

  조건검색 HHDFS76410000  /uapi/overseas-price/v1/quotations/inquire-search
    request : AUTH "" · EXCD · CO_YN_*/CO_ST_*/CO_EN_* triplets (PRICECUR currency units,
              RATE %, VALX market cap in THOUSANDS, SHAR, VOLUME shares, AMT turnover in
              THOUSANDS, EPS, PER) · KEYB ""
    response: output1 {zdiv stat crec trec nrec} · output2 [{symb last shar valx plow
              phigh popen tvol rate diff sign avol eps per rank e_ordyn}]
    ⚠️ MEASURED: at most ~100 rows come back, ordered PRICE-DESC (crec=100 vs trec=1191
    observed) — this TR is a FILTER axis, never a "top by liquidity" source.

  거래대금순위 HHDFS76320010  /uapi/overseas-stock/v1/ranking/trade-pbmn
    request : AUTH "" · EXCD · NDAY("0"=당일) · VOL_RANG("0"=전체) · PRC1/PRC2(가격 필터)
              · KEYB ""
    response: output1 {zdiv stat crec trec nrec} · output2 [{rank symb name ename last
              sign diff rate tvol tamt a_tamt pask pbid excd rsym e_ordyn}] — top ~100 by
              dollar turnover, rank-ordered. THIS is the universe's liquidity primary axis.

Unit contract (MEASURED, cross-TR: 조건검색 ``avol`` == pbmn ``tamt`` for the same symbol):
turnover (avol/tamt) = plain USD · valx = THOUSANDS of USD (mirrors the request unit).
crec < trec means the server truncated the result set — surfaced (no silent cap).
"""
from __future__ import annotations

import logging
from dataclasses import dataclass

from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.kis.transport import KisApiError

logger = logging.getLogger(__name__)

US_SEARCH_TR_ID = "HHDFS76410000"
US_SEARCH_PATH = "/uapi/overseas-price/v1/quotations/inquire-search"
US_PBMN_TR_ID = "HHDFS76320010"
US_PBMN_PATH = "/uapi/overseas-stock/v1/ranking/trade-pbmn"


@dataclass(frozen=True)
class UsScreenFilters:
    """Server-side condition-search filters. ``None`` = filter unused (CO_YN omitted).

    Values are in NATURAL units (USD price, USD market cap, USD daily turnover, shares) —
    the params builder converts to the TR's official units (VALX/AMT in thousands).
    """

    min_price_usd: float | None = None
    max_price_usd: float | None = None
    min_market_cap_usd: float | None = None
    min_volume_shares: float | None = None
    min_turnover_usd: float | None = None


@dataclass(frozen=True)
class UsScreenRow:
    """One screening hit (조건검색 output2 row or pbmn ranking row, unit-normalized)."""

    symbol: str
    excd: str
    last: float
    rate: float                       # change % (verbatim 'rate')
    tvol: float                       # volume, shares
    turnover_usd: float               # 조건검색 avol / pbmn tamt — USD (cross-TR measured)
    market_cap_usd: float | None      # 조건검색 valx*1000 (측정: 천 USD) · pbmn = None(미제공)
    rank: int | None
    ename: str = ""                   # 영문종목명 (pbmn 제공·조건검색 미제공="") — 펀드 판별 입력


# English-name markers of a fund/ETP wrapper (issuer brands + wrapper words), from the
# LIVE enames KIS actually serves (probe 2026-07-12: 'INVESCO QQQ TRUST UNIT SER 1',
# 'INVESCO EXCHANGE TRADED FD TR ...', 'UNITED STATES OIL FUND LP ...', 'SPDR GOLD
# TRUST ...'). Need: the turnover top is ETF-heavy and the low-vol factor systematically
# crowns T-bill ETFs (SGOV was scan #1) — funds are not the single-stock setups this
# system trades (research §1). Word tokens are word-boundary matched; bare "TRUST" is
# deliberately ABSENT ('NORTHERN TRUST' is a bank). Known accepted false positive:
# IVZ ('INVESCO LTD', the asset manager's own stock) — one name, documented trade-off.
# Residual coverage (조건검색 axis has no ename) is a registered latent (research §6).
PROBABLE_FUND_ENAME_TOKENS: tuple[str, ...] = (
    "ETF", "ETN", "ISHARES", "SPDR", "VANGUARD", "PROSHARES", "DIREXION",
    "GRANITESHARES", "GRAYSCALE", "WISDOMTREE", "VANECK", "INVESCO", "FUND", "FD",
)
PROBABLE_FUND_ENAME_PHRASES: tuple[str, ...] = (
    "EXCHANGE TRADED",
)


def is_probable_fund(ename: str) -> bool:
    """True when the English security name carries a fund/ETP wrapper marker."""
    upper = ename.upper()
    if any(phrase in upper for phrase in PROBABLE_FUND_ENAME_PHRASES):
        return True
    words = set(upper.replace("-", " ").replace("(", " ").replace(")", " ").split())
    return any(tok in words for tok in PROBABLE_FUND_ENAME_TOKENS)


@dataclass(frozen=True)
class UsScreenPage:
    """Parsed screen result for one exchange + server-side truncation facts."""

    excd: str
    rows: tuple[UsScreenRow, ...]
    crec: int  # 현재조회종목수 (returned)
    trec: int  # 전체조회종목수 (matched server-side)

    @property
    def truncated(self) -> bool:
        return 0 < self.crec < self.trec


def _yn_st_en(name: str, lo: float | None, hi: float | None, scale: float = 1.0) -> dict:
    """One CO_YN_x/CO_ST_x/CO_EN_x triplet. Absent bounds → filter unused (empty strings)."""
    if lo is None and hi is None:
        return {f"CO_YN_{name}": "", f"CO_ST_{name}": "", f"CO_EN_{name}": ""}
    # KIS wants both ends when the filter is on; an open end uses a wide sentinel bound.
    lo_v = 0.0 if lo is None else lo / scale
    hi_v = 999_999_999_999.0 if hi is None else hi / scale
    return {
        f"CO_YN_{name}": "1",
        f"CO_ST_{name}": f"{lo_v:.4f}".rstrip("0").rstrip("."),
        f"CO_EN_{name}": f"{hi_v:.4f}".rstrip("0").rstrip("."),
    }


def build_search_params(excd: str, filters: UsScreenFilters) -> dict:
    """Official request params for one exchange (thousands conversion for VALX/AMT)."""
    params: dict[str, str] = {"AUTH": "", "EXCD": excd, "KEYB": ""}
    params.update(_yn_st_en("PRICECUR", filters.min_price_usd, filters.max_price_usd))
    params.update(_yn_st_en("RATE", None, None))
    params.update(_yn_st_en("VALX", filters.min_market_cap_usd, None, scale=1_000.0))
    params.update(_yn_st_en("SHAR", None, None))
    params.update(_yn_st_en("VOLUME", filters.min_volume_shares, None))
    params.update(_yn_st_en("AMT", filters.min_turnover_usd, None, scale=1_000.0))
    params.update(_yn_st_en("EPS", None, None))
    params.update(_yn_st_en("PER", None, None))
    return params


def _f(raw: object) -> float | None:
    try:
        return float(str(raw))
    except (TypeError, ValueError):
        return None


def _i(raw: object) -> int:
    v = _f(raw)
    return int(v) if v is not None else 0


def parse_screen_rows(excd: str, output2: list) -> tuple[UsScreenRow, ...]:
    """조건검색 output2 → rows. A row without a usable symbol or positive last is dropped
    (honest — a screener hit we cannot price is not a universe member, never fabricated)."""
    rows: list[UsScreenRow] = []
    for item in output2:
        if not isinstance(item, dict):
            continue
        symb = str(item.get("symb") or "").strip().upper()
        last = _f(item.get("last"))
        if not symb or last is None or last <= 0:
            continue
        rank_v = _f(item.get("rank"))
        valx = _f(item.get("valx"))
        rows.append(
            UsScreenRow(
                symbol=symb,
                excd=excd,
                last=last,
                rate=_f(item.get("rate")) or 0.0,
                tvol=_f(item.get("tvol")) or 0.0,
                turnover_usd=_f(item.get("avol")) or 0.0,
                market_cap_usd=valx * 1_000.0 if valx is not None and valx > 0 else None,
                rank=int(rank_v) if rank_v is not None else None,
            )
        )
    return tuple(rows)


def parse_pbmn_rows(output2: list) -> tuple[UsScreenRow, ...]:
    """거래대금순위 output2 → rows (excd comes IN the row — probe-verified). No market cap
    on this TR (None, honest — the ADV liquidity gate is the durable cut downstream)."""
    rows: list[UsScreenRow] = []
    for item in output2:
        if not isinstance(item, dict):
            continue
        symb = str(item.get("symb") or "").strip().upper()
        last = _f(item.get("last"))
        if not symb or last is None or last <= 0:
            continue
        rank_v = _f(item.get("rank"))
        rows.append(
            UsScreenRow(
                symbol=symb,
                excd=str(item.get("excd") or "").strip() or "?",
                last=last,
                rate=_f(item.get("rate")) or 0.0,
                tvol=_f(item.get("tvol")) or 0.0,
                turnover_usd=_f(item.get("tamt")) or 0.0,
                market_cap_usd=None,
                rank=int(rank_v) if rank_v is not None else None,
                ename=str(item.get("ename") or "").strip(),
            )
        )
    return tuple(rows)


def fetch_us_screen(
    client: KisReadOnlyClient, excd: str, filters: UsScreenFilters
) -> UsScreenPage:
    """Run the condition search on one exchange. KIS error or malformed payload →
    honest-empty page (crec/trec 0) — the universe builder decides what a missing
    exchange means; nothing is fabricated."""
    try:
        envelope = client.query(
            tr_id=US_SEARCH_TR_ID,
            path=US_SEARCH_PATH,
            params=build_search_params(excd, filters),
        )
    except KisApiError as exc:
        logger.warning("us_screen %s KIS error: %s", excd, exc)
        return UsScreenPage(excd=excd, rows=(), crec=0, trec=0)
    output1 = envelope.get("output1")
    output2 = envelope.get("output2")
    crec = _i(output1.get("crec")) if isinstance(output1, dict) else 0
    trec = _i(output1.get("trec")) if isinstance(output1, dict) else 0
    rows = parse_screen_rows(excd, output2) if isinstance(output2, list) else ()
    page = UsScreenPage(excd=excd, rows=rows, crec=crec, trec=trec)
    if page.truncated:
        logger.warning(
            "us_screen %s truncated server-side: returned %d of %d matches "
            "(tighten filters or add pagination — no silent cap)",
            excd, page.crec, page.trec,
        )
    return page


def fetch_us_trade_pbmn(
    client: KisReadOnlyClient,
    excd: str,
    *,
    min_price_usd: float | None = None,
    nday: str = "0",
    vol_rang: str = "0",
) -> UsScreenPage:
    """Top-~100-by-dollar-turnover ranking for one exchange (the universe primary axis).

    ``NDAY="0"`` = 당일 기준(직전 세션 데이터 — probe-verified off-session). Truncation
    (crec<trec) is EXPECTED here — a ranking IS a deliberate top-cut, so it is reported
    on the page but not warn-logged. Errors → honest-empty page.
    """
    params = {
        "AUTH": "",
        "EXCD": excd,
        "NDAY": nday,
        "VOL_RANG": vol_rang,
        "KEYB": "",
        "PRC1": _fmt_price(min_price_usd),
        "PRC2": "",
    }
    try:
        envelope = client.query(tr_id=US_PBMN_TR_ID, path=US_PBMN_PATH, params=params)
    except KisApiError as exc:
        logger.warning("us_pbmn %s KIS error: %s", excd, exc)
        return UsScreenPage(excd=excd, rows=(), crec=0, trec=0)
    output1 = envelope.get("output1")
    output2 = envelope.get("output2")
    crec = _i(output1.get("crec")) if isinstance(output1, dict) else 0
    trec = _i(output1.get("trec")) if isinstance(output1, dict) else 0
    rows = parse_pbmn_rows(output2) if isinstance(output2, list) else ()
    return UsScreenPage(excd=excd, rows=rows, crec=crec, trec=trec)


def _fmt_price(value: float | None) -> str:
    if value is None or value <= 0:
        return ""
    return f"{value:.4f}".rstrip("0").rstrip(".")
