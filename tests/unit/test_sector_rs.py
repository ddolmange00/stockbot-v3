"""Tests for sector relative-strength (SCAN-9): pure signal + lookup + 분류 어댑터 + enrichment.

Pure cross-sectional math (cap-weighting, market return, rank, leading/lagging), the symbol→RS
lookup, KIS 마스터 업종 분류 어댑터, and the soft-tag vote/enrich wiring (family_scores empty,
data-honest omit).

DK-18 S8(2026-09-03): 분류 소스가 KRX MDC 프레임(업종명+등락률+시총 한 덩어리)에서 **KIS 종목
마스터 단일**로 바뀌었다. 마스터는 업종만 주므로 어댑터 테스트도 "프레임 파싱"이 아니라 "분류 귀속 +
무분류 정직 표기"를 잠근다. S9-a(2026-09-05): 수치축(등락률·시총)은 per-date OHLCV 캐시에서 오고,
분류와 수치축을 잇는 순수 조립(``build_sector_members``)이 **탈락 사유를 종류별로 센다** — 라이브
판독·evidence 배선은 ``test_live_providers.py`` 소관이다.
"""
from __future__ import annotations

import math

import pytest

from stockbot.market_data.sector_rs import (
    SectorMemberReturn,
    SectorRsLookup,
    SectorRsParams,
    compute_sector_rs_map,
)
from stockbot.markets.kr.sources.krx_sector import (
    CAP_SOURCE_MISSING,
    CAP_SOURCE_OFFICIAL,
    CAP_SOURCE_VALUE_MASTER,
    SectorAssignment,
    build_sector_members,
    sector_taxonomy_from_kis_master,
)
from stockbot.strategies.signals.enrich import (
    TAG_SECTOR_LAGGING,
    TAG_SECTOR_LEADING,
    enrich_sector,
    sector_rs_vote,
)


def _m(symbol: str, sector: str, cap: float, ret: float) -> SectorMemberReturn:
    return SectorMemberReturn(symbol=symbol, sector=sector, market_cap_krw=cap, return_pct=ret)


def _three_sectors() -> list[SectorMemberReturn]:
    members: list[SectorMemberReturn] = []
    for i in range(3):
        members.append(_m(f"A{i}", "AA", 100.0, 10.0))   # +10%
        members.append(_m(f"B{i}", "BB", 100.0, 0.0))    # flat
        members.append(_m(f"C{i}", "CC", 100.0, -10.0))  # -10%
    return members


# ── pure RS map ──────────────────────────────────────────────────────────────

def test_sector_rs_map_leading_lagging_and_market():
    m = compute_sector_rs_map(_three_sectors())
    assert set(m) == {"AA", "BB", "CC"}
    assert m["AA"].market_return_pct == pytest.approx(0.0)   # equal caps, returns avg to 0
    assert m["AA"].cap_weighted_return_pct == pytest.approx(10.0)
    assert m["AA"].rs_pct == pytest.approx(10.0)
    assert m["AA"].rank == 1 and m["CC"].rank == 3
    assert m["AA"].is_leading is True and m["AA"].is_lagging is False
    assert m["CC"].is_lagging is True and m["CC"].is_leading is False
    assert m["BB"].is_leading is False and m["BB"].is_lagging is False  # middle = neutral


def test_sector_rs_cap_weighting():
    # one huge-cap +0% name dominates a sector's cap-weighted return vs a small +100% name
    members = [
        _m("big", "AA", 1_000_000.0, 0.0),
        _m("small", "AA", 1.0, 100.0),
        _m("x", "AA", 1.0, 0.0),
        _m("b1", "BB", 100.0, 5.0), _m("b2", "BB", 100.0, 5.0), _m("b3", "BB", 100.0, 5.0),
        _m("c1", "CC", 100.0, -5.0), _m("c2", "CC", 100.0, -5.0), _m("c3", "CC", 100.0, -5.0),
    ]
    m = compute_sector_rs_map(members)
    # AA cap-weighted return ~0 (big name dominates), not the ~33% equal-weight mean
    assert m["AA"].cap_weighted_return_pct < 1.0


def test_sector_rs_drops_small_sectors():
    members = [*_three_sectors(), _m("D0", "DD", 100.0, 50.0), _m("D1", "DD", 100.0, 50.0)]
    m = compute_sector_rs_map(members, SectorRsParams(min_members=3))
    assert "DD" not in m   # only 2 members < min_members → excluded


def test_sector_rs_no_rank_when_too_few_sectors():
    members = [
        _m("a1", "AA", 100.0, 10.0), _m("a2", "AA", 100.0, 10.0), _m("a3", "AA", 100.0, 10.0),
        _m("b1", "BB", 100.0, -10.0), _m("b2", "BB", 100.0, -10.0), _m("b3", "BB", 100.0, -10.0),
    ]
    m = compute_sector_rs_map(members, SectorRsParams(min_sectors_for_rank=3))
    # RS still computed but no leading/lagging flagged (n=2 < min_sectors_for_rank)
    assert m["AA"].rs_pct == pytest.approx(10.0)
    assert m["AA"].is_leading is False and m["BB"].is_lagging is False


def test_sector_rs_skips_nonfinite_and_empty():
    assert compute_sector_rs_map([]) == {}
    bad = [_m("x", "AA", math.nan, 10.0), _m("y", "AA", -5.0, 10.0)]  # all caps invalid
    assert compute_sector_rs_map(bad) == {}


def test_sector_rs_params_reject_overlapping_quantiles():
    with pytest.raises(ValueError, match="must be <= 1"):
        SectorRsParams(leading_quantile=0.6, lagging_quantile=0.6)
    with pytest.raises(ValueError, match="must be in"):
        SectorRsParams(leading_quantile=0.0)


def test_sector_rs_leading_lagging_mutually_exclusive():
    # even with maximal (0.5/0.5) quantiles and a small n, no sector is both leading and lagging
    members = []
    for s, r in [("AA", 10.0), ("BB", 0.0), ("CC", -10.0)]:
        for i in range(3):
            members.append(_m(f"{s}{i}", s, 100.0, r))
    m = compute_sector_rs_map(
        members, SectorRsParams(leading_quantile=0.5, lagging_quantile=0.5)
    )
    for sig in m.values():
        assert not (sig.is_leading and sig.is_lagging)


# ── SectorRsLookup ────────────────────────────────────────────────────────────

def test_sector_rs_lookup_resolves_symbol_sector():
    look = SectorRsLookup(_three_sectors())
    assert look.get_sector_rs("A0").is_leading is True
    assert look.get_sector_rs("C0").is_lagging is True
    assert look.get_sector_rs("UNKNOWN") is None  # symbol not in any sector


# ── KIS 마스터 분류 어댑터 ────────────────────────────────────────────────────

class _KisRow:
    def __init__(self, name: str, sector: str, blank_reason: str = "") -> None:
        self.name = name
        self.sector = sector
        self.blank_reason = blank_reason


class _Taxonomy:
    def __init__(self, rows) -> None:
        self.rows = rows


def test_taxonomy_maps_symbols_to_sectors_and_counts_named_rows():
    rows, stats = sector_taxonomy_from_kis_master(
        _Taxonomy({
            "005930": _KisRow("삼성전자", "전기전자"),
            "005380": _KisRow("현대차", "운송장비·부품"),
        })
    )

    assert rows["005930"] == SectorAssignment(sector="전기전자", name="삼성전자")
    assert (stats.total, stats.from_kis, stats.kis_code_only, stats.unclassified) == (2, 2, 0, 0)


def test_unresolved_sector_name_keeps_the_code_value_and_is_counted_separately():
    """한글명을 못 받았으면 **코드값 그대로** 노출한다 — 그룹핑은 정확하고 이름은 날조하지 않는다."""
    rows, stats = sector_taxonomy_from_kis_master(
        _Taxonomy({"000660": _KisRow("SK하이닉스", "0013", blank_reason="sector_name_unresolved")})
    )

    assert rows["000660"].sector == "0013"
    assert (stats.from_kis, stats.kis_code_only) == (0, 1)


def test_unassigned_sector_stays_empty_without_a_krx_fallback():
    """KIS 가 업종을 안 준 종목(스팩 등)은 ""로 남는다 — 구 KRX 업종명 폴백은 삭제됐다."""
    rows, stats = sector_taxonomy_from_kis_master(
        _Taxonomy({"900000": _KisRow("스팩1호", "")})
    )

    assert rows["900000"] == SectorAssignment(sector="", name="스팩1호")
    assert stats.unclassified == 1


def test_missing_taxonomy_is_empty_not_fabricated():
    for taxonomy in (None, object(), _Taxonomy(["not", "a", "dict"])):
        rows, stats = sector_taxonomy_from_kis_master(taxonomy)
        assert rows == {}
        assert stats.total == 0


# ── 수치축 member 조립(S9-a: 분류 + 등락률/시총 → cross-section) ─────────────────

def _assignments(**by_symbol) -> dict:
    return {sym: SectorAssignment(sector=sec, name=sym) for sym, sec in by_symbol.items()}


def test_build_sector_members_joins_returns_and_caps_with_source_counts():
    """분류 + 수익률 + 시총 → cross-section, 그리고 **시총 출처를 센다**(가중치 계보)."""
    members, stats = build_sector_members(
        _assignments(A="AA", B="AA", C="BB"),
        return_pct_fn={"A": 5.0, "B": -1.0, "C": 2.0}.get,
        market_cap_fn=lambda t: (
            (1e11, CAP_SOURCE_OFFICIAL) if t != "B" else (2e11, CAP_SOURCE_VALUE_MASTER)
        ),
    )

    assert [(m.symbol, m.sector, m.market_cap_krw, m.return_pct) for m in members] == [
        ("A", "AA", 1e11, 5.0), ("B", "AA", 2e11, -1.0), ("C", "BB", 1e11, 2.0)
    ]
    assert (stats.classified, stats.members) == (3, 3)
    assert (stats.cap_official, stats.cap_value_master) == (2, 1)


def test_build_sector_members_drops_unclassified_symbols_without_counting_them():
    """업종 없는 종목은 후보 자체가 아니다 — 가짜 섹터 버킷도, coverage 분모 오염도 없다."""
    members, stats = build_sector_members(
        _assignments(A="AA", SPAC=""),
        return_pct_fn=lambda t: 1.0,
        market_cap_fn=lambda t: (1e11, CAP_SOURCE_OFFICIAL),
    )

    assert [m.symbol for m in members] == ["A"]
    assert stats.classified == 1  # 무분류 종목은 분모에 안 들어간다


def test_build_sector_members_counts_missing_return_and_missing_cap_separately():
    """빠진 종목은 **사유별로** 센다 — 결손이 조용하면 '약한 섹터'와 '표본 빠진 섹터'가 섞인다."""
    members, stats = build_sector_members(
        _assignments(A="AA", B="AA", C="AA"),
        return_pct_fn={"A": 5.0, "B": 1.0}.get,          # C = series 사용 불가
        market_cap_fn=lambda t: (
            (1e11, CAP_SOURCE_OFFICIAL) if t == "A" else (None, CAP_SOURCE_MISSING)
        ),
    )

    assert [m.symbol for m in members] == ["A"]
    assert (stats.classified, stats.members) == (3, 1)
    assert (stats.no_return, stats.cap_missing) == (1, 1)


def test_build_sector_members_rejects_non_positive_caps_instead_of_weighting_zero():
    """시총 0/음수는 '작은 종목'이 아니라 **모르는 값**이다 — cap-weight 에 넣지 않는다."""
    members, stats = build_sector_members(
        _assignments(A="AA"),
        return_pct_fn=lambda t: 1.0,
        market_cap_fn=lambda t: (0.0, CAP_SOURCE_OFFICIAL),
    )

    assert members == []
    assert stats.cap_missing == 1


# ── enrichment vote ──────────────────────────────────────────────────────────

def test_sector_rs_vote_leading():
    look = SectorRsLookup(_three_sectors())
    v = sector_rs_vote(look.get_sector_rs("A0"))
    assert v is not None
    assert v.votes == [TAG_SECTOR_LEADING]
    assert v.family_scores == {}
    assert v.allowed_playbooks == []  # soft tag — no playbook/level/activation


def test_sector_rs_vote_lagging():
    look = SectorRsLookup(_three_sectors())
    v = sector_rs_vote(look.get_sector_rs("C0"))
    assert v.votes == [TAG_SECTOR_LAGGING]


def test_sector_rs_vote_neutral_and_none():
    look = SectorRsLookup(_three_sectors())
    # 중립(중간 섹터)도 percentile raw 는 무조건 emit(rs_rating 동형·selection 편향 방지 —
    # owner 2026-07-12 전부 주입): rank 2/3 → (3-2)/(3-1)x100 = 50.
    v = sector_rs_vote(look.get_sector_rs("B0"))
    assert v is not None and v.votes == []
    assert v.raw_factors == {"sector_rs_pctile": 50.0}
    assert sector_rs_vote(None) is None  # 미랭크만 omit


def test_sector_rs_vote_pctile_endpoints():
    """rank 1(최강) → 100 · rank n(최약) → 0 (parameter-free affine — 섹터 universe percentile)."""
    look = SectorRsLookup(_three_sectors())
    assert sector_rs_vote(look.get_sector_rs("A0")).raw_factors == {"sector_rs_pctile": 100.0}
    assert sector_rs_vote(look.get_sector_rs("C0")).raw_factors == {"sector_rs_pctile": 0.0}


def test_enrich_sector_omits_without_provider():
    assert enrich_sector("A0") == []


def test_enrich_sector_with_provider():
    look = SectorRsLookup(_three_sectors())
    votes = enrich_sector("A0", sector_rs_provider=look)
    assert len(votes) == 1 and votes[0].votes == [TAG_SECTOR_LEADING]
