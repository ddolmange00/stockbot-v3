from __future__ import annotations

import pytest

from stockbot.markets.kr.market_context.sector_flow import (
    SectorFlowError,
    SectorFlowSnapshot,
    aggregate_sector_flow,
)
from stockbot.markets.kr.sources.kis_sector_master import KisSectorRow, KisSectorTaxonomy
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay


def _taxonomy() -> KisSectorTaxonomy:
    return KisSectorTaxonomy(
        rows={
            "005930": KisSectorRow(code="005930", name="삼성전자", sector="전기·전자",
                                   sector_code="013", market="KOSPI"),
            "000660": KisSectorRow(code="000660", name="SK하이닉스", sector="전기·전자",
                                   sector_code="013", market="KOSPI"),
            "051910": KisSectorRow(code="051910", name="LG화학", sector="화학",
                                   sector_code="009", market="KOSPI"),
            "900000": KisSectorRow(code="900000", name="스팩", sector="",
                                   sector_code="0000", market="KOSDAQ",
                                   blank_reason="업종 미부여"),
        },
        fetched_at_utc="2026-07-30T08:00:00+00:00", asof="20260730",
    )


def test_aggregate_sums_by_sector_and_drops_unclassified() -> None:
    flows = {
        "005930": InvestorFlowDay(date="20260730", foreign_net=1000.0, inst_net=500.0),
        "000660": InvestorFlowDay(date="20260730", foreign_net=-300.0, inst_net=200.0),
        "051910": InvestorFlowDay(date="20260730", foreign_net=-800.0, inst_net=-100.0),
        "900000": InvestorFlowDay(date="20260730", foreign_net=9999.0, inst_net=9999.0),
    }
    snap = aggregate_sector_flow(
        market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        taxonomy=_taxonomy(), flows=flows,
    )
    by_code = {row.sector_code: row for row in snap.sectors}
    # 전기·전자: (1000-300) 외국인, (500+200) 기관
    assert by_code["013"].foreign_net == 700.0
    assert by_code["013"].institution_net == 700.0
    assert by_code["013"].total_net == 1400.0
    assert by_code["013"].symbol_count == 2 and by_code["013"].covered_count == 2
    # 화학: 단일 종목
    assert by_code["009"].total_net == -900.0
    # 스팩(업종 미부여)은 섹터를 만들지 않는다 — 9999 오염 없음
    assert "0000" not in by_code
    assert snap.universe_count == 3 and snap.covered_count == 3
    # total_net 내림차순 정렬
    assert [row.sector_code for row in snap.sectors] == ["013", "009"]


def test_missing_and_wrong_date_flow_lowers_coverage_not_faked_zero() -> None:
    flows = {
        "005930": InvestorFlowDay(date="20260730", foreign_net=1000.0, inst_net=0.0),
        # 000660 결측, 051910 은 다른 날짜(전일)
        "051910": InvestorFlowDay(date="20260729", foreign_net=-800.0, inst_net=-100.0),
    }
    snap = aggregate_sector_flow(
        market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        taxonomy=_taxonomy(), flows=flows,
    )
    by_code = {row.sector_code: row for row in snap.sectors}
    # 전기·전자: 005930 만 covered(1/2), 000660 결측은 0 으로 둔갑하지 않음
    assert by_code["013"].covered_count == 1 and by_code["013"].symbol_count == 2
    assert by_code["013"].foreign_net == 1000.0
    # 화학: 051910 이 전일 데이터라 covered 0 — 잘못된 날짜를 오늘로 합산하지 않는다
    assert by_code["009"].covered_count == 0 and by_code["009"].total_net == 0.0
    assert snap.covered_count == 1


def test_snapshot_round_trip_preserves_values_and_coverage() -> None:
    flows = {"005930": InvestorFlowDay(date="20260730", foreign_net=1000.0, inst_net=500.0)}
    snap = aggregate_sector_flow(
        market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        taxonomy=_taxonomy(), flows=flows,
    )
    restored = SectorFlowSnapshot.from_dict(snap.to_dict())
    assert restored == snap
    assert restored.source_unit == "KIS_TR_PBMN"  # native 백만원 — 환산 없음


def test_snapshot_rejects_covered_exceeding_universe() -> None:
    with pytest.raises(SectorFlowError):
        SectorFlowSnapshot(
            market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
            source_unit="KIS_TR_PBMN", sectors=(), universe_count=1, covered_count=2,
        )


def test_build_snapshot_loops_universe_fail_soft_and_paces() -> None:
    """EOD 조립: 종목별 fetch 를 순회하되 실패는 결측 처리(전체 안 죽임)하고 호출 간 페이싱한다."""
    from scripts.run_eod_sector_flow import build_sector_flow_snapshot

    per_symbol = {
        "005930": [InvestorFlowDay(date="20260730", foreign_net=1000.0, inst_net=500.0)],
        "000660": [InvestorFlowDay(date="20260730", foreign_net=-300.0, inst_net=200.0)],
        # 051910 은 fetch 가 예외 → 결측(fail-soft)
        # 900000(업종 미부여)은 애초 조회하지 않는다
    }

    def fetch_flow(code):
        if code == "051910":
            raise RuntimeError("KIS transient")
        return per_symbol.get(code, [])

    sleeps: list[float] = []
    errors: list[str] = []
    snap = build_sector_flow_snapshot(
        taxonomy=_taxonomy(), fetch_flow=fetch_flow, market="KR",
        data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        calls_per_sec=8.0, sleep=sleeps.append, on_error=lambda c, e: errors.append(c),
    )
    by_code = {row.sector_code: row for row in snap.sectors}
    assert by_code["013"].covered_count == 2 and by_code["013"].total_net == 1400.0
    assert by_code["009"].covered_count == 0  # 051910 실패 → 결측(0 으로 둔갑 안 함)
    assert errors == ["051910"]
    # 업종 미부여(900000)는 조회 안 함 → fetch 호출 3건(005930·000660·051910)만 페이싱
    assert len(sleeps) == 3 and all(s > 0 for s in sleeps)


def test_dataset_cross_section_feeds_the_sector_sum_in_won() -> None:
    """investor_flows 단면(DAT-29 ②): 행 = 원 금액, 거래 없음 = 0 으로 합산, 모름 = 빠짐(0 으로 둔갑 안 함)."""
    from scripts.run_eod_sector_flow import build_sector_flow_snapshot, dataset_flows

    def cell(foreign, institution):
        return {"groups": {"foreign": {"net_value": foreign}, "institution": {"net_value": institution}}}

    window = {
        "sessions": ["2026-07-30"],
        "cells": {
            "005930": [cell(1_000_000_000, 500_000_000)],
            "000660": ["NO_TRADE"],
            "051910": [None],
            "035420": [{"groups": {"foreign": {"net_value": 1}}}],  # 기관 군 없음 → 모름
        },
    }
    flows = dataset_flows(window, "2026-07-30")
    assert flows["005930"].foreign_net == 1_000_000_000.0
    assert flows["000660"].foreign_net == 0.0 and flows["000660"].inst_net == 0.0
    assert "051910" not in flows and "035420" not in flows
    snap = build_sector_flow_snapshot(
        taxonomy=_taxonomy(), fetch_flow=lambda code: (flows[code],) if code in flows else (),
        market="KR", data_date="2026-07-30", asof="2026-07-30T19:00:00+09:00", source_unit="KRW",
    )
    assert snap.source_unit == "KRW"
    by_code = {row.sector_code: row for row in snap.sectors}
    assert by_code["013"].covered_count == 2 and by_code["013"].total_net == 1_500_000_000.0
    assert by_code["009"].covered_count == 0
    with pytest.raises(ValueError):
        dataset_flows({"sessions": ["2026-07-29"], "cells": {}}, "2026-07-30")


def _two_board_taxonomy(*, kosdaq_member_market: str = "KOSDAQ") -> KisSectorTaxonomy:
    """KIS 업종코드는 보드마다 따로 — 같은 이름 '전기·전자' 가 코스피 0013 · 코스닥 1028 두 코드."""
    return KisSectorTaxonomy(
        rows={
            "005930": KisSectorRow(code="005930", name="삼성전자", sector="전기·전자",
                                   sector_code="0013", market="KOSPI"),
            "091990": KisSectorRow(code="091990", name="코스닥전자A", sector="전기·전자",
                                   sector_code="1028", market="KOSDAQ"),
            "086520": KisSectorRow(code="086520", name="코스닥전자B", sector="전기·전자",
                                   sector_code="1028", market=kosdaq_member_market),
        },
        fetched_at_utc="2026-07-30T08:00:00+00:00", asof="20260730",
    )


def test_board_is_taken_from_the_taxonomy_market() -> None:
    snap = aggregate_sector_flow(
        market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        taxonomy=_taxonomy(), flows={},
    )
    by_code = {row.sector_code: row for row in snap.sectors}
    assert by_code["013"].board == "KOSPI" and by_code["013"].board_blank_reason is None
    assert by_code["013"].to_dict()["board"] == "KOSPI"


def test_same_sector_name_on_two_boards_stays_two_rows_told_apart_by_board() -> None:
    flows = {
        "005930": InvestorFlowDay(date="20260730", foreign_net=1000.0, inst_net=0.0),
        "091990": InvestorFlowDay(date="20260730", foreign_net=10.0, inst_net=0.0),
        "086520": InvestorFlowDay(date="20260730", foreign_net=20.0, inst_net=0.0),
    }
    snap = aggregate_sector_flow(
        market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        taxonomy=_two_board_taxonomy(), flows=flows,
    )
    rows = [row.to_dict() for row in snap.sectors]
    assert [(r["sector"], r["sector_code"], r["board"], r["total_net"]) for r in rows] == [
        ("전기·전자", "0013", "KOSPI", 1000.0),
        ("전기·전자", "1028", "KOSDAQ", 30.0),
    ]


def test_board_disagreement_within_one_code_is_null_with_reason_not_a_guess() -> None:
    snap = aggregate_sector_flow(
        market="KR", data_date="2026-07-30", asof="2026-07-30T18:00:00+09:00",
        taxonomy=_two_board_taxonomy(kosdaq_member_market="KOSPI"), flows={},
    )
    row = {r.sector_code: r for r in snap.sectors}["1028"]
    assert row.board is None
    assert row.board_blank_reason is not None and "KOSDAQ·KOSPI" in row.board_blank_reason
    assert SectorFlowSnapshot.from_dict(snap.to_dict()) == snap


def test_snapshot_without_board_fields_still_reads_as_board_unknown() -> None:
    """board 이전 스냅샷(같은 sector_flow.v1) — 필드가 없으면 None(보드를 지어내지 않는다)."""
    raw = {
        "schema_version": "sector_flow.v1", "market": "KR", "data_date": "2026-07-30",
        "asof": "2026-07-30T18:00:00+09:00", "source_unit": "KRW",
        "universe_count": 2, "covered_count": 1,
        "sectors": [{
            "sector": "전기·전자", "sector_code": "0013", "foreign_net": 1.0,
            "institution_net": 2.0, "total_net": 3.0, "symbol_count": 2, "covered_count": 1,
        }],
    }
    row = SectorFlowSnapshot.from_dict(raw).sectors[0]
    assert row.board is None and row.board_blank_reason is None
