"""스캔 펀넬 오케스트레이터 (Phase 1-B, 스캔 계층 배선).

부품(순수 함수)들을 하나의 스캔 실행으로 엮는다. 데이터소스는 BarProvider seam으로
주입 — 라이브 KIS 어댑터(월요일 probe 후 배선)와 fake/test 공급자가 같은 계약 구현.
오케스트레이터 자체는 주입형 bar로 휴장에도 end-to-end 테스트 가능.

체인(아키텍처 funnel 순서):
  provider.get_universe_bars
  → filter_universe(시총·거래대금·가격)
  → check_quality(STALE/CORRUPT 스탬프 + 불량 심볼 scout서 제외)
  → run_scout(RVOL+레벨)
  → per scout: classify → route → run_all_specialists → ScoredCandidate
  → rank
  → write_candidate_file (provenance 각인, atomic)

데이터품질 정책: check_quality가 flag한 심볼(stale/corrupt)은 scout 대상서 제외(쓰레기
미분석), 단 전체 품질 status는 파일에 스탬프(소비자가 최종 판단). ⚠️check_quality는
corrupt 있으면 early-return이라 corrupt만 나열(stale 가려짐) — coarse 한계, scout/classify
자체 가드에 의존. 근본수정은 check_quality 계약 변경 필요(별도).
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Protocol, runtime_checkable

from common.utils.logging import get_logger
from common.utils.provenance import new_run_id
from v3_discord.scanner.candidate_ranker import rank
from v3_discord.scanner.candidate_type_classifier import classify
from v3_discord.scanner.candidate_writer import write_candidate_file
from v3_discord.scanner.cheap_scout_runner import run_scout
from v3_discord.scanner.data_quality_gate import check_quality
from v3_discord.scanner.engine_router import route
from v3_discord.scanner.models import BarData, ScoredCandidate
from v3_discord.scanner.specialist_runner import run_all_specialists
from v3_discord.scanner.universe_filter import filter_universe

log = get_logger(__name__)


@runtime_checkable
class BarProvider(Protocol):
    """universe bar 데이터소스 seam.

    라이브 KIS 어댑터(월요일)·fake/test 공급자가 구현. name은 provenance/품질 스탬프용.
    """

    name: str

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        ...


@dataclass(frozen=True)
class ScanReport:
    """스캔 1회 실행 요약(파일 생산 후)."""

    path: Path | None
    market: str
    scan_mode: str
    trading_date: str
    run_id: str
    data_quality: str
    universe_count: int      # provider가 준 전체
    filtered_count: int      # filter_universe 통과
    clean_count: int         # 품질 flag 제외 후 scout 대상
    scout_count: int         # scout 통과
    candidate_count: int     # 파일에 기록(top_n)


def run_scan(
    provider: BarProvider,
    market: str,
    scan_mode: str,
    trading_date: str,
    output_dir: Path,
    *,
    top_n: int = 10,
    run_id: str | None = None,
    expires_hours_from_open: float = 7.0,
) -> ScanReport:
    """펀넬을 1회 실행하고 candidate 파일을 생산.

    데이터소스는 provider 주입(네트워크 격리 테스트 가능). 빈 결과도 정직하게
    품질 스탬프된 빈 candidate 파일을 쓴다(스캔은 돌았으나 통과 0).
    """
    if run_id is None:
        run_id = new_run_id()

    raw = provider.get_universe_bars(market, trading_date)
    universe = filter_universe(raw)
    quality = check_quality(universe, trading_date, provider=provider.name)

    # 품질 flag된 심볼은 scout 대상서 제외(쓰레기 미분석). 전체 status는 파일에 스탬프.
    dirty = set(quality.stale_symbols)
    clean = {sym: bar for sym, bar in universe.items() if sym not in dirty}

    scouts = run_scout(clean)

    scored: list[ScoredCandidate] = []
    for sc in scouts:
        classified = classify(sc)
        engines = route(classified)
        votes = run_all_specialists(engines, classified)
        scored.append(ScoredCandidate(classified=classified, specialist_votes=votes))

    ranked = rank(scored)  # 전체 랭킹; writer가 top_n으로 절단

    path = write_candidate_file(
        ranked,
        trading_date,
        market,
        scan_mode,
        quality,
        output_dir,
        top_n=top_n,
        expires_hours_from_open=expires_hours_from_open,
        run_id=run_id,
    )

    report = ScanReport(
        path=path,
        market=market,
        scan_mode=scan_mode,
        trading_date=trading_date,
        run_id=run_id,
        data_quality=quality.status,
        universe_count=len(raw),
        filtered_count=len(universe),
        clean_count=len(clean),
        scout_count=len(scouts),
        candidate_count=min(len(ranked), top_n),
    )
    log.info(
        "scan_complete",
        extra={
            "run_id": run_id,
            "market": market,
            "scan_mode": scan_mode,
            "data_quality": quality.status,
            "universe": report.universe_count,
            "filtered": report.filtered_count,
            "scouts": report.scout_count,
            "candidates": report.candidate_count,
        },
    )
    return report
