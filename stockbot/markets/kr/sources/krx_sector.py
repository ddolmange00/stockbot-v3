"""KR 종목→업종 분류 + 섹터 RS 수치축 어댑터 — **KIS 마스터 + per-date OHLCV 캐시**(DK-18 S9-a).

구 구현은 pykrx ``get_market_sector_classifications`` 프레임(업종명 + 등락률 + 시가총액)을 authed
KRX MDC 세션으로 받아 왔고, KIS 마스터는 그 프레임의 **업종명 축만** 덮는 오버레이였다(SH-8.15).
owner 결정("krx 완전히 빼고", 2026-09-03 · 계정 CD007 잠금)으로 MDC 경로를 폐기하면서 두 축이
갈렸고, S8 시점에는 수치축 소스가 없어 섹터 RS 가 전면 omit 이었다. S9-a 가 그 수치축을 **이미
있는 로컬 캐시**로 복원했다(추가 API 콜 0):

* **업종 분류(taxonomy)** — KIS 종목 마스터(``kis_sector_master``)가 **유일 소스**다.
  무인증 정적 zip 이라 로그인·API 콜 0 이다. 업종코드가 있는데 한글명을 못 받았으면 **코드값을
  그대로** 섹터로 노출하고(그룹핑은 정확·이름 날조 0), KIS 가 업종을 부여하지 않았거나 마스터에
  종목 자체가 없으면 **분류 없음**으로 남긴다 — 구 KRX 업종명 폴백은 삭제했다.
* **RS 수치축(등락률·시가총액)** — per-date 전시장 OHLCV 캐시(``krx_ohlcv_cache`` envelope v2)가
  소스다. 등락률 = 완료 세션 anchor 종가 / N세션 전 종가(캐시 계약 = 원주가. 창 안에 **확정**
  조정기준이 둘 이상 섞인 종목은 ``history_fetch`` 가 omit 하고, 계보 미상 v1 날짜는 omit 하지
  않되 evidence 에 각인한다), 시총 = 같은 파일의 공식 ``official`` MKTCAP, 결손 시 KIS 밸류
  마스터(``kis_value_master.json``)의 시총으로 폴백하고 **어느 쪽을 썼는지 센다**
  (:class:`SectorRsNumericStats`). 두 소스 다 이미 스캐너가 채워 두는 로컬 파일이라 조립 비용은
  디스크 판독뿐이다. 소스가 여전히 없는 상태(콜드 캐시·창 미달)만
  :data:`SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE` 로 omit 한다 — 날조도, 조용한 0 도 아니다.

파일명은 ``krx_sector`` 를 유지한다 — "KR 섹터 어댑터"라는 역할은 그대로이고, 이름 변경은
전 참조 이동이라 이 슬라이스 밖이다.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass

from stockbot.market_data.sector_rs import SectorMemberReturn

# 섹터 RS 를 이번 스캔에서 만들 수 없는 사유(소비자가 로그·health 에 그대로 싣는 안정 토큰).
# ①수치축 창 자체가 없음(캐시 콜드 — 캐시된 완료 거래일 2개 미만) ②창은 있으나 cross-section 에
# 들어간 종목이 0(분류 0 또는 전 종목 series/시총 결손).
SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE = "SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE"
SECTOR_RS_CROSS_SECTION_EMPTY = "SECTOR_RS_CROSS_SECTION_EMPTY"

# 섹터 RS 수익률 창(완료 세션 수). US 축(``us_scan.UsScanConfig.sector_rs_horizon_days`` = 21)과
# 같은 prior 를 쓴다 — 섹터 로테이션 모멘텀은 월 단위 지속성이 근거이고(Asness-Moskowitz-Pedersen
# 2013), 1일 등락률은 구 pykrx 프레임이 한 콜로 주던 값이라 쓰였을 뿐이다(그 v1 docstring 이
# "multi-day return is a later extension" 이라고 남겼다). **UNMEASURED_PRIOR** — Track2 forward
# 판정 전까지 측정된 값이 아니며 ``SECTOR_RS_HORIZON_SESSIONS`` env 로 조정한다.
SECTOR_RS_HORIZON_SESSIONS_DEFAULT = 21

# 시가총액 출처 라벨(가중치의 계보 — 공식 per-date 값인지 마스터 스냅샷 폴백인지).
CAP_SOURCE_OFFICIAL = "cache_official_mktcap"
CAP_SOURCE_VALUE_MASTER = "kis_value_master"
CAP_SOURCE_MISSING = ""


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


@dataclass(frozen=True)
class SectorRsNumericStats:
    """수치축 조립 계측 — cross-section 에서 **몇 종목이 왜 빠졌는지**를 센다.

    RS 는 cross-section 이라 결손이 조용하면 "약한 섹터"와 "표본이 빠진 섹터"가 구분되지 않는다.
    그래서 탈락 사유를 종류별로 세어 provenance/evidence 로 내보낸다(coverage = members/classified).
    """

    classified: int = 0       # 업종이 있어 수치축 후보가 된 종목
    members: int = 0          # 최종 cross-section 진입(수익률 ∧ 양의 시총)
    no_return: int = 0        # 창 양 끝 완료봉 부재/CA 갭/조정기준 혼합 → series 사용 불가
    cap_official: int = 0     # 공식 per-date MKTCAP 사용
    cap_value_master: int = 0  # 밸류 마스터 시총 폴백 사용
    cap_missing: int = 0      # 시총을 어디서도 못 얻음(가중 불가 → 제외)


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


def build_sector_members(
    assignments: Mapping[str, SectorAssignment],
    *,
    return_pct_fn: Callable[[str], float | None],
    market_cap_fn: Callable[[str], tuple[float | None, str]],
) -> tuple[list[SectorMemberReturn], SectorRsNumericStats]:
    """분류 + 수치축 조회자 → ``compute_sector_rs_map`` 이 먹는 cross-section + 계측.

    순수 함수다(I/O 없음) — 두 조회자가 캐시 판독을 캡슐화한다:
      · ``return_pct_fn(ticker)`` → 창 수익률 %(예: +3.2). ``None`` = 그 종목 series 사용 불가
        (창 양 끝 완료봉 부재 / corporate-action 갭 / 조정기준 혼합 → 캐시가 이미 omit).
      · ``market_cap_fn(ticker)`` → ``(시총 KRW, 출처 라벨)``. ``(None, "")`` = 어디서도 못 얻음.

    업종이 빈("") 종목은 후보에서 제외한다(가짜 섹터 버킷 금지 — US ``build_us_sector_members``
    와 같은 규율). 수익률·시총 중 하나라도 없으면 그 종목만 빠지고 **사유가 계수된다** —
    cross-section 결손이 조용하면 "약한 섹터"와 "표본 빠진 섹터"가 구분되지 않기 때문이다.
    """
    members: list[SectorMemberReturn] = []
    classified = no_return = cap_official = cap_master = cap_missing = 0
    for ticker, assignment in assignments.items():
        if not assignment.sector:
            continue
        classified += 1
        ret_pct = return_pct_fn(ticker)
        if ret_pct is None:
            no_return += 1
            continue
        cap, cap_source = market_cap_fn(ticker)
        if cap is None or cap <= 0:
            cap_missing += 1
            continue
        if cap_source == CAP_SOURCE_OFFICIAL:
            cap_official += 1
        elif cap_source == CAP_SOURCE_VALUE_MASTER:
            cap_master += 1
        members.append(
            SectorMemberReturn(
                symbol=ticker,
                sector=assignment.sector,
                market_cap_krw=cap,
                return_pct=ret_pct,
            )
        )
    return members, SectorRsNumericStats(
        classified=classified,
        members=len(members),
        no_return=no_return,
        cap_official=cap_official,
        cap_value_master=cap_master,
        cap_missing=cap_missing,
    )


__all__ = [
    "CAP_SOURCE_MISSING",
    "CAP_SOURCE_OFFICIAL",
    "CAP_SOURCE_VALUE_MASTER",
    "SECTOR_RS_CROSS_SECTION_EMPTY",
    "SECTOR_RS_HORIZON_SESSIONS_DEFAULT",
    "SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE",
    "SectorAssignment",
    "SectorRsNumericStats",
    "SectorTaxonomyStats",
    "build_sector_members",
    "sector_taxonomy_from_kis_master",
]
