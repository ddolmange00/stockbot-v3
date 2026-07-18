"""Tests for sector relative-strength (SCAN-9): pure signal + lookup + KRX adapter + enrichment.

Pure cross-sectional math (cap-weighting, market return, rank, leading/lagging), the symbol→RS
lookup, the classification parser/builder, and the soft-tag vote/enrich wiring (family_scores
empty, data-honest omit).
"""
from __future__ import annotations

import math

import pandas as pd
import pytest
from trade.observe.providers.krx_sector import (
    KrxSectorParseError,
    SectorClassRow,
    build_sector_members,
    parse_sector_classifications,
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


# ── KRX adapter ───────────────────────────────────────────────────────────────

def _class_df(rows: dict[str, tuple[str, float, float]]):
    """{ticker: (업종명, 등락률, 시가총액)}."""
    tickers = list(rows)
    return pd.DataFrame(
        {
            "종목명": [f"name_{t}" for t in tickers],
            "업종명": [rows[t][0] for t in tickers],
            "등락률": [rows[t][1] for t in tickers],
            "시가총액": [rows[t][2] for t in tickers],
        },
        index=tickers,
    )


def test_parse_sector_classifications():
    df = _class_df({"005930": ("전기전자", 1.5, 4e14), "005380": ("운송장비·부품", -0.8, 5e13)})
    parsed = parse_sector_classifications(df)
    assert parsed["005930"] == SectorClassRow(
        sector="전기전자", return_pct=1.5, market_cap_krw=4e14, name="name_005930")


def test_parse_missing_column_raises():
    df = pd.DataFrame({"종목명": ["x"], "업종명": ["전기전자"]}, index=["005930"])  # no 등락률/시총
    with pytest.raises(KrxSectorParseError, match="missing column"):
        parse_sector_classifications(df)


def test_parse_empty_frame():
    assert parse_sector_classifications(pd.DataFrame()) == {}


def test_build_sector_members_drops_empty_sector():
    rows = {
        "005930": SectorClassRow("전기전자", 1.5, 4e14),
        "999999": SectorClassRow("", 2.0, 1e12),  # empty 업종명 → dropped
    }
    members = build_sector_members(rows)
    assert len(members) == 1 and members[0].symbol == "005930"


def test_parse_nan_sector_becomes_empty_and_drops():
    # a NaN/None 업종명 must not survive as a "nan" pseudo-sector
    df = pd.DataFrame(
        {
            "종목명": ["a", "b", "c"],
            "업종명": ["전기전자", float("nan"), None],
            "등락률": [1.0, 2.0, 3.0],
            "시가총액": [1e14, 1e12, 1e12],
        },
        index=["005930", "111111", "222222"],
    )
    parsed = parse_sector_classifications(df)
    assert parsed["111111"].sector == ""   # NaN → ""
    assert parsed["222222"].sector == ""   # None → ""
    members = build_sector_members(parsed)
    assert {m.symbol for m in members} == {"005930"}  # only the real sector survives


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
