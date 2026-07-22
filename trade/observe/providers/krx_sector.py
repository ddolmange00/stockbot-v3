"""KRX sector classification → SectorMemberReturn adapter (SCAN-9 sector RS).

``get_market_sector_classifications(date, market)`` returns, per ticker, its 업종명 (sector),
종가, 시가총액 (market cap), AND 등락률 (the day's % change) in ONE authed call: a
stock→sector taxonomy and a 1-day return. The RS horizon is 1 trading day for this v1
(self-contained, no reference-date plumbing); a multi-day return is a later extension once
the Track2 verdict shows 1-day sector RS carries edge.

⚠️ **업종(sector) 축의 1차 소스는 더 이상 이 프레임이 아니다(SH-8.15, 2026-07-22)**. KRX 는
MDC 로그인 + 스크래핑 의존이라 로그인이 깨지면 업종 축이 통째로 죽는다(실사고: 2026-07-21
``runner_krx_mdc_login_failed`` → 섹터 RS 전면 omit). 이제 **KIS 마스터 파일이 1차**이고
(``kis_sector_master`` — 로그인·API 콜 0 의 정적 다운로드) 이 프레임의 업종명은 **폴백**으로만
쓰인다(:func:`apply_kis_sector_taxonomy`). 이중화 유지를 위해 KRX 경로는 삭제하지 않는다.
등락률·시가총액(RS 의 수치 축)은 **여전히 이 프레임이 유일 소스**다 — 소유 SH 는 아래 참조.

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


@dataclass(frozen=True)
class SectorTaxonomyOverlayStats:
    """오버레이 결과 계측 — 조용한 강등 금지(어느 종목이 어떤 사유로 무섹터가 됐는지 남긴다)."""

    total: int = 0
    from_kis: int = 0                 # KIS 마스터가 업종명을 준 종목
    kis_code_only: int = 0            # 업종코드는 있으나 한글명 미해석(코드값 그대로 노출)
    kis_unassigned_krx_kept: int = 0  # KIS 미분류 → KRX 업종명으로 폴백 성공
    krx_fallback_missing: int = 0     # KIS 마스터에 종목 자체가 없음 → KRX 업종명 유지
    unclassified: int = 0             # 양쪽 다 없음 → sector "" (소비자가 drop)


def apply_kis_sector_taxonomy(
    rows: dict[str, SectorClassRow],
    taxonomy: object | None,
) -> tuple[dict[str, SectorClassRow], SectorTaxonomyOverlayStats]:
    """SH-8.15: KRX 분류 행의 **업종명 축만** KIS 마스터 분류로 교체한다(KIS 1차 · KRX 폴백).

    등락률·시가총액은 손대지 않는다 — 이 오버레이는 taxonomy(종목→업종) 축의 소스 교체이지
    수치 축의 교체가 아니다. 종목명(``name``)은 KRX 가 비어 있을 때만 KIS 마스터 값으로 채운다
    (additive — 기존 소비자 ``listed_names_out`` 무회귀).

    폴백 규칙(조용한 강등 금지):
      * KIS 가 업종명을 줌 → 그 값으로 교체
      * KIS 업종코드는 있으나 한글명 미해석 → **코드값을 그대로** sector 로(그룹핑은 정확)
      * KIS 가 '업종 미부여'(마스터 0000)로 표시 → KRX 업종명이 있으면 그것을 유지(폴백),
        없으면 "" (소비자 ``build_sector_members`` 가 drop)
      * KIS 마스터에 종목 자체가 없음(신규상장·마스터 지연) → KRX 업종명 유지

    ``taxonomy`` 가 None(마스터 확보 실패)이면 입력을 그대로 돌려준다 = 구 KRX 단독 거동(회귀 0).
    """
    stats = SectorTaxonomyOverlayStats(total=len(rows))
    if taxonomy is None:
        return rows, stats

    kis_rows = getattr(taxonomy, "rows", None)
    if not isinstance(kis_rows, dict):
        return rows, stats

    from_kis = code_only = unassigned_kept = missing = unclassified = 0
    out: dict[str, SectorClassRow] = {}
    for ticker, row in rows.items():
        kis = kis_rows.get(ticker)
        if kis is None:
            missing += 1
            sector, name = row.sector, row.name
            if not sector:
                unclassified += 1
        elif kis.sector:
            sector = kis.sector
            name = row.name or kis.name
            if kis.blank_reason == "sector_name_unresolved":
                code_only += 1
            else:
                from_kis += 1
        else:
            # KIS 가 업종을 부여하지 않은 종목(스팩 등) — KRX 업종명이 있으면 폴백.
            sector = row.sector
            name = row.name or kis.name
            if sector:
                unassigned_kept += 1
            else:
                unclassified += 1
        out[ticker] = SectorClassRow(
            sector=sector,
            return_pct=row.return_pct,
            market_cap_krw=row.market_cap_krw,
            name=name,
        )
    return out, SectorTaxonomyOverlayStats(
        total=len(rows),
        from_kis=from_kis,
        kis_code_only=code_only,
        kis_unassigned_krx_kept=unassigned_kept,
        krx_fallback_missing=missing,
        unclassified=unclassified,
    )
