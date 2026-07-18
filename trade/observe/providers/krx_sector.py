"""KRX sector classification → SectorMemberReturn adapter (SCAN-9 sector RS).

``get_market_sector_classifications(date, market)`` returns, per ticker, its 업종명 (sector),
종가, 시가총액 (market cap), AND 등락률 (the day's % change) — everything the cross-sectional
sector RS needs in ONE authed call: the authoritative stock→sector taxonomy (no fragile
sector-index name mapping — members aggregate under their own 업종명) and a 1-day return. The
RS horizon is 1 trading day for this v1 (self-contained, no reference-date plumbing); a
multi-day return is a later extension once the Track2 verdict shows 1-day sector RS carries edge.

Pure parser (``parse_sector_classifications``) + pure builder (``build_sector_members``) + thin
fetch wrapper (``fetch_sector_classifications``, fetch_fn-injectable for network-free tests).
authed KRX session required (MDC). Honest: required columns missing → raise (fail-loud, V2
field-name accident guard); NaN cells preserved then dropped downstream; empty 업종명 dropped.
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from trade.shared.quant.sector_rs import SectorMemberReturn

_COL_SECTOR = "업종명"
_COL_PCT = "등락률"
_COL_MCAP = "시가총액"
_COL_NAME = "종목명"  # 상장사명(뉴스 관련성 토큰 판정의 사전 — 부산물·optional)


class KrxSectorParseError(RuntimeError):
    """sector-classification frame missing a required column (fail-loud, no guessing)."""


@dataclass(frozen=True)
class SectorClassRow:
    sector: str
    return_pct: float          # 등락률 = the day's % change (e.g. -0.80)
    market_cap_krw: float
    # 상장사명(종목명 컬럼) — 뉴스 관련성 필터의 상장사 사전 부산물(2026-07-18). 컬럼 부재/비문자열
    # → ""(optional·기존 소비자 무영향).
    name: str = ""


_NULL_SECTOR_TOKENS = frozenset({"<NA>", "nan", "NaN", "None", "NaT", ""})


def _clean_sector(name: object) -> str:
    """Sector name → trimmed str, or "" for any null (None / float NaN / pd.NA / NaT). A missing
    업종명 must NOT survive as a "nan"/"<NA>" pseudo-sector (would form a bogus sector group)."""
    if name is None:
        return ""
    if isinstance(name, float) and math.isnan(name):
        return ""
    s = str(name).strip()
    return "" if s in _NULL_SECTOR_TOKENS else s


def _to_float(value: object) -> float:
    if value is None:
        return math.nan
    try:
        return float(value)
    except (TypeError, ValueError):
        try:
            return float(str(value).replace(",", "").strip())
        except (TypeError, ValueError):
            return math.nan


def parse_sector_classifications(df: Any) -> dict[str, SectorClassRow]:
    """pykrx get_market_sector_classifications frame → {ticker: SectorClassRow}.

    Required columns: 업종명/등락률/시가총액 (index = 종목코드). Missing → KrxSectorParseError.
    Empty frame → {}. NaN pct/mcap preserved (downstream drops non-finite).
    """
    if getattr(df, "empty", False):
        return {}
    columns = list(getattr(df, "columns", []))
    required = (_COL_SECTOR, _COL_PCT, _COL_MCAP)
    missing = [c for c in required if c not in columns]
    if missing:
        raise KrxSectorParseError(
            f"KRX sector-classification frame missing column(s) {missing}; got {columns}"
        )
    sec, pct, cap = df[_COL_SECTOR], df[_COL_PCT], df[_COL_MCAP]
    names = df[_COL_NAME] if _COL_NAME in columns else None
    out: dict[str, SectorClassRow] = {}
    for ticker in df.index:
        key = str(ticker).strip()
        raw_name = names[ticker] if names is not None else ""
        out[key] = SectorClassRow(
            sector=_clean_sector(sec[ticker]),
            return_pct=_to_float(pct[ticker]),
            market_cap_krw=_to_float(cap[ticker]),
            name=raw_name.strip() if isinstance(raw_name, str) else "",
        )
    return out


def build_sector_members(rows: dict[str, SectorClassRow]) -> list[SectorMemberReturn]:
    """classification rows → [SectorMemberReturn]. Drops empty-sector tickers; non-finite
    cap/return are kept here and filtered by the cap-weighting math (honest, no fabrication)."""
    members: list[SectorMemberReturn] = []
    for ticker, row in rows.items():
        if not row.sector:
            continue
        members.append(
            SectorMemberReturn(
                symbol=ticker,
                sector=row.sector,
                market_cap_krw=row.market_cap_krw,
                return_pct=row.return_pct,
            )
        )
    return members


def fetch_sector_classifications(
    date_yyyymmdd: str,
    market: str = "KOSPI",
    fetch_fn: Callable[[str, str], Any] | None = None,
) -> dict[str, SectorClassRow]:
    """Live per-ticker sector classification fetch → {ticker: SectorClassRow}.

    authed KRX session required. fetch_fn injectable (network-free tests). Default = pykrx
    ``get_market_sector_classifications(date, market)``.
    """
    if fetch_fn is None:
        from pykrx import stock

        fetch_fn = stock.get_market_sector_classifications

    return parse_sector_classifications(fetch_fn(date_yyyymmdd, market))
