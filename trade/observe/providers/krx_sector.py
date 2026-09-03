"""KR 종목→업종 분류 어댑터 — **KIS 종목 마스터 단일 소스**(DK-18 S8 최종 purge, 2026-09-03).

구 구현은 pykrx ``get_market_sector_classifications`` 프레임(업종명 + 등락률 + 시가총액)을 authed
KRX MDC 세션으로 받아 왔고, KIS 마스터는 그 프레임의 **업종명 축만** 덮는 오버레이였다(SH-8.15).
owner 결정("krx 완전히 빼고", 2026-09-03 · 계정 CD007 잠금)으로 MDC 경로를 폐기하면서 두 축이
갈렸다:

* **업종 분류(taxonomy)** — KIS 종목 마스터(``kis_sector_master``)가 **유일 소스**가 됐다.
  무인증 정적 zip 이라 로그인·API 콜 0 이다. 업종코드가 있는데 한글명을 못 받았으면 **코드값을
  그대로** 섹터로 노출하고(그룹핑은 정확·이름 날조 0), KIS 가 업종을 부여하지 않았거나 마스터에
  종목 자체가 없으면 **분류 없음**으로 남긴다 — 구 KRX 업종명 폴백은 삭제했다.
* **RS 수치축(등락률·시가총액)** — 소스가 **없다**. KIS 마스터는 시총을 갖지만 일별 등락률이
  없고, 지수 아카이브(``index_bars``)는 업종 22종만 있으며 KOSDAQ 은 미수집이다. 그래서 섹터 RS
  는 **날조하지 않고 omit** 하며, 사유는 :data:`SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE` 로 소비자
  (``live_providers.build_sector_rs_provider``)가 health/로그에 그대로 싣는다. 수치축 이관
  (아카이브 ``index_bars`` 또는 KIS ``FHPUP02140000``)은 별도 슬라이스 소관이다.

파일명은 ``krx_sector`` 를 유지한다 — "KR 섹터 분류 어댑터"라는 역할은 그대로이고, 이름 변경은
전 참조 이동이라 이 슬라이스 밖이다.
"""
from __future__ import annotations

from dataclasses import dataclass

# 섹터 RS 를 이번 스캔에서 만들 수 없는 사유(소비자가 로그·health 에 그대로 싣는 안정 토큰).
SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE = "SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE"


@dataclass(frozen=True)
class SectorAssignment:
    """종목 1건의 업종 귀속(KIS 마스터). 수치축(등락률·시총)은 이 어댑터가 알지 못한다."""

    sector: str   # "" = 분류 없음(소비자가 drop)
    name: str = ""


@dataclass(frozen=True)
class SectorTaxonomyStats:
    """분류 결과 계측 — 조용한 강등 금지(몇 종목이 어떤 사유로 무섹터인지 남긴다)."""

    total: int = 0
    from_kis: int = 0       # KIS 마스터가 업종 한글명을 준 종목
    kis_code_only: int = 0  # 업종코드는 있으나 한글명 미해석(코드값 그대로 노출)
    unclassified: int = 0   # KIS 가 업종 미부여(스팩 등) → sector ""


def sector_taxonomy_from_kis_master(
    taxonomy: object | None,
) -> tuple[dict[str, SectorAssignment], SectorTaxonomyStats]:
    """KIS 마스터 분류 스냅샷 → ``{ticker: SectorAssignment}`` + 계측.

    ``taxonomy`` 는 :class:`kis_sector_master.KisSectorTaxonomy` (또는 ``rows`` dict 를 가진 동형
    객체)다. ``None``/형식 불일치 = 마스터 확보 실패 → 빈 맵 + ``total=0``(구 KRX 폴백 없음 —
    분류가 없으면 없다고 말한다).
    """
    rows = getattr(taxonomy, "rows", None)
    if not isinstance(rows, dict):
        return {}, SectorTaxonomyStats()

    out: dict[str, SectorAssignment] = {}
    from_kis = code_only = unclassified = 0
    for ticker, row in rows.items():
        sector = str(getattr(row, "sector", "") or "").strip()
        name = str(getattr(row, "name", "") or "").strip()
        if sector:
            if getattr(row, "blank_reason", "") == "sector_name_unresolved":
                code_only += 1
            else:
                from_kis += 1
        else:
            unclassified += 1
        out[str(ticker).strip()] = SectorAssignment(sector=sector, name=name)
    return out, SectorTaxonomyStats(
        total=len(out),
        from_kis=from_kis,
        kis_code_only=code_only,
        unclassified=unclassified,
    )


__all__ = [
    "SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE",
    "SectorAssignment",
    "SectorTaxonomyStats",
    "sector_taxonomy_from_kis_master",
]
