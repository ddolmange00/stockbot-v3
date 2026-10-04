#!/usr/bin/env python3
"""태그 edge — 러너가 발견한 후보의 태그별 forward 적중(국장·미장 각각). Python 은 실행만 한다.

    python scripts/ops/data_jobs/tag_edge.py --market KR|US [--data-root data]
        [--runtime-state C:/stock/state ...] [--compute-bin C:\\stock\\bin\\stock-analysis.exe]

계산 = Rust ``stock-analysis tag-edge`` (`rust/stock-analysis/src/tag_edge.rs`, 측정 전용·매매 권한 0):

* 입력 = 러너 상태 폴더의 ``runtime.sqlite`` 세대 15 ``candidate_tag``(읽기 전용) — 후보마다 그 종목
  스크린이 결정한 태그(추세 템플릿·리더십·엔진 태그·검색식·후보 유형·등급 축·Family,
  `stock_strategy::candidate_tags`) + lake ``bars/market=<M>/tf=D1``(그 시각에 알 수 있던 봉만).
* 판정 = 스크린 계산 시각 뒤 처음 여는 세션의 고가 vs 그 앞 세션 종가, 왕복비용(국장 = 레거시 측정
  size-aware 비용, 미장 = 러너 미장 비용표) 뺀 상승 ≥ 5% 면 적중. 세션 미도래는 PENDING(실패로 세지
  않음) · 봉 결손·가격 단절은 UNKNOWN. 두 층 = 태그별 적중률 lift(이항 p) · 세션 층화 정확 검정(MH 위험차),
  둘 다 BHY FDR 0.10.
* 출력 = 분석 lake ``tag_edge_obs`` · ``tag_edge_stats``(``market=<M>``) — 데스크 발굴 > 검색식 탭
  "태그 적중 한 줄"이 읽는다. 2026-10-04 까지의 ``learning/verdict_reports/KR_tag_verdict_<날짜>.json`` ·
  ``KR_edge_<날짜>.json``(legacy 스캔 ``engine_votes`` 기준, 국장 전용)은 이 작업이 더 쓰지 않는다.

``--runtime-state`` 는 여러 번 줄 수 있다(기본 = 배포 상태 폴더 ``C:/stock/state``). 계산기 실행 파일이 없으면
(리드 배포 전) 원천 실패로 끝낸다 — 숫자를 만들지 않는다.

권장 일정: 국장 19:00 KST(18:30 일봉 적재 뒤) · 미장 07:30 KST(미장 일봉 적재 뒤).
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "tag_edge"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
DEFAULT_RUNTIME_STATE = "C:/stock/state"
#: stock-analysis exit codes → job exit codes (0 done · 1 usage · 2 input · 3 lake commit).
EXIT_OF = {0: rd.EXIT_OK, 1: rd.EXIT_USAGE, 2: rd.EXIT_SOURCE, 3: rd.EXIT_WRITE}
TIMEOUT_SECONDS = 1800


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="태그 edge(러너 후보 태그 · 국장·미장)")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--runtime-state", action="append", default=None,
        help=f"러너 상태 폴더(runtime.sqlite 를 읽기 전용으로 연다, 여러 번 가능 · 기본 {DEFAULT_RUNTIME_STATE})",
    )
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN, help="stock-analysis 실행 파일")
    return parser


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    binary = Path(args.compute_bin)
    if not binary.is_file():
        log(f"계산기 없음: {binary} — stock-analysis tag-edge 가 배포되기 전에는 측정하지 않는다")
        return rd.EXIT_SOURCE
    states = args.runtime_state or [DEFAULT_RUNTIME_STATE]
    command = [str(binary), "tag-edge", "--market", args.market, "--data-root", str(data_root)]
    for state in states:
        command += ["--runtime-state", str(state)]
    started = time.monotonic()
    try:
        proc = subprocess.run(
            command, capture_output=True, text=True, encoding="utf-8", errors="replace",
            check=False, timeout=TIMEOUT_SECONDS,
        )
    except subprocess.TimeoutExpired:
        log(f"stock-analysis tag-edge 시간 초과({TIMEOUT_SECONDS}s)")
        return rd.EXIT_SOURCE
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    log(f"stock-analysis tag-edge exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
    return EXIT_OF.get(proc.returncode, rd.EXIT_SOURCE)


if __name__ == "__main__":
    raise SystemExit(main())
