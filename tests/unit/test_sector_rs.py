"""Tests for sector relative-strength (SCAN-9): pure signal + lookup + 분류 어댑터 + enrichment.

Pure cross-sectional math (cap-weighting, market return, rank, leading/lagging), the symbol→RS
lookup, KIS 마스터 업종 분류 어댑터, and the soft-tag vote/enrich wiring (family_scores empty,
data-honest omit).

DK-18 S8(2026-09-03): 분류 소스가 KRX MDC 프레임(업종명+등락률+시총 한 덩어리)에서 **KIS 종목
마스터 단일**로 바뀌었다. 마스터는 업종만 주고 수치축(등락률·시총)은 주지 않으므로, 어댑터 테스트도
"프레임 파싱"이 아니라 "분류 귀속 + 무분류 정직 표기"를 잠근다.
"""
from __future__ import annotations

import math

import pytest
from trade.observe.providers.krx_sector import (
    SectorAssignment,
    sector_taxonomy_from_kis_master,
)
from trade.shared.quant.sector_rs import (
    SectorMemberReturn,
    SectorRsLookup,
    SectorRsParams,
    compute_sector_rs_map,
)
from trade.strategy.signals.enrich import (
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
