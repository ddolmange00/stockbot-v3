#!/usr/bin/env python3
"""검색식 셋업 사실 — 러너가 읽는 features 세트 ``scan_setup``(국장·미장 각각). Python 은 실행만 한다.

    python scripts/ops/data_jobs/setup_facts.py --market KR|US [--data-root data] [--part facts|events]
        [--compute-bin C:\\stock\\bin\\stock-analysis.exe]

계산 = Rust ``stock-analysis setup-facts --mode commit`` (`rust/stock-analysis/src/setup_facts.rs`, 계약 =
`plan/impl/IMP-50-DATA.md` §19): 그날 ``scan-setups`` 판정을 종목마다 ``scan_setup__as_of``·``scan_setup__scanned`` 와
발화한 셋업별 bucket·진입선·무효화선·하드 손절·ATR·진입선 거리(ATR)·근접 여부(0.5 ATR)·근접 점수·관찰 전용 표지로 낸다.
대표님 결정 2026-10-06(검색식 측정 4가지): 근접 = 진입선 거리 상한 0.5 ATR + 점수 · C5 H2 = 관찰(가중 0) · 하한 = KR
₩50억·US $1천만 · 셋업별 기저율 누적. 사실이지 가중이 아니다 — 러너는 관찰로 읽는다. 행의 ``ts_ns`` = 실행 순간(지식
시점)이라 실행마다 새 스냅샷이 추가된다(하루 한 번이 기본).

계산기 실행 파일이 없거나 ``setup-facts`` 를 모르는 판이면(리드 배포 전) 끝낸다 — 사실을 만들지 않는다.

``--part events`` = ``stock-analysis setup-events --mode commit``: 셋업별 기저율 장부(분석 lake ``setup_events.v1``, 최근 250
세션 창 · 20세션 추적 — 결정 ④ "기저율 누적"; 러너 입력이 아니다). 창 전체를 한 스냅샷으로 쓰고 내용이 같으면 쓰지 않는다.
미장은 약 2분·1.5 GB(79 측정 2026-10-06)라 주 1회 한가한 시각에 돌린다.

권장 일정(facts): ``screen_inputs`` 바로 뒤 — 국장 평일 21:40 KST(그날 일봉·분석 유니버스 뒤) · 미장 화~토 20:50 KST(20:20 미장
일봉 확정 재수집 뒤, 21:00 주 스캔 전 — 07:15 아틀라스는 시간외 진행 중의 잠정치, 리드 10-07). 예약 등록 = 이 판을 담은 배포 뒤(리드).
"""

from __future__ import annotations

import argparse
import sys
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd
from screen_inputs import DEFAULT_COMPUTE_BIN, run_compute

JOB = "setup_facts"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="검색식 셋업 사실(scan_setup · 국장·미장)")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--part", choices=("facts", "events"), default="facts", help="facts = 셋업 사실 · events = 기저율 장부"
    )
    parser.add_argument(
        "--compute-bin", default=DEFAULT_COMPUTE_BIN, help="stock-analysis 실행 파일"
    )
    return parser


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    binary = Path(args.compute_bin)
    if not binary.is_file():
        log(f"계산기 없음: {binary} — stock-analysis 셋업 사실·기저율이 배포되기 전에는 만들지 않는다")
        return rd.EXIT_SOURCE
    verb = "setup-facts" if args.part == "facts" else "setup-events"
    command = [str(binary), verb, "--market", args.market, "--data-root", str(data_root),
               "--mode", "commit"]  # fmt: skip
    return run_compute(command, log)


if __name__ == "__main__":
    raise SystemExit(main())
