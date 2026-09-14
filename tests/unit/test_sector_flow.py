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
