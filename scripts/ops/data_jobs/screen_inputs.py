#!/usr/bin/env python3
"""검색식 입력 태그 — 러너 §3 검색식이 읽는 ``scrin_fund``·``scrin_flow``·``scrin_short``(국장·미장 각각). Python 은 실행만 한다.

    python scripts/ops/data_jobs/screen_inputs.py --market KR|US [--data-root data]
        [--families fund,flow,short] [--compute-bin C:\\stock\\bin\\stock-analysis.exe]

계산 = Rust ``stock-analysis screen-inputs --mode commit`` (`rust/stock-analysis/src/screen_inputs.rs`, 관측 전용·가중 0,
`plan/DAT.md` DAT-24): 분석 lake ``fundamental_periods`` · ``state/acc_inputs/<M>`` 최신 문서 ·
``state/krx_supply_short`` · features ``us_shint`` → features ``scope=INSTRUMENT`` 세트 ``scrin_*``.
값 1 = Present · 0 = Absent · MISSING 행 = Unknown(기준 미달·원천 결손은 Absent 가 아니다). 행의 ``ts_ns`` = 실행
순간(지식 시점)이라 실행마다 새 스냅샷이 추가된다(재실행도 ``added``, 하루 한 번이 기본).

계산기 실행 파일이 없으면(리드 배포 전) 원천 실패로 끝낸다 — 태그를 만들지 않는다.

권장 일정: 국장 평일 21:30 KST(19:30 ``ACC inputs KR``·20:30 ``Analysis universe KR`` 뒤) · 미장 매일 10:00 KST
(07:45 ``open_data us_shint``·08:30 ``Analysis universe US`` 뒤, 22:30 개장 전).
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

JOB = "screen_inputs"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: stock-analysis exit codes → job exit codes (0 done · 1 usage · 2 input · 3 lake commit).
EXIT_OF = {0: rd.EXIT_OK, 1: rd.EXIT_USAGE, 2: rd.EXIT_SOURCE, 3: rd.EXIT_WRITE}
TIMEOUT_SECONDS = 1800


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="검색식 입력 태그(scrin_fund·scrin_flow·scrin_short · 국장·미장)"
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--families", default=None, help="fund,flow,short 중 일부(기본 = 전부)")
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
        log(
            f"계산기 없음: {binary} — stock-analysis screen-inputs 가 배포되기 전에는 태그를 만들지 않는다"
        )
        return rd.EXIT_SOURCE
    command = [str(binary), "screen-inputs", "--market", args.market, "--data-root", str(data_root),
               "--mode", "commit"]  # fmt: skip
    if args.families:
        command += ["--families", args.families]
    return run_compute(command, log)


def run_compute(command: list[str], log) -> int:
    """``stock-analysis <verb> …`` 한 번 — 출력은 job 로그로, 종료코드는 job 종료코드로(``setup_facts`` 도 쓴다)."""
    verb = command[1]
    started = time.monotonic()
    try:
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=TIMEOUT_SECONDS,
        )
    except subprocess.TimeoutExpired as exc:
        for line in rd.timed_out_lines(exc):
            log(line)
        log(f"stock-analysis {verb} 시간 초과({TIMEOUT_SECONDS}s)")
        return rd.EXIT_SOURCE
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    log(f"stock-analysis {verb} exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
    return EXIT_OF.get(proc.returncode, rd.EXIT_SOURCE)


if __name__ == "__main__":
    raise SystemExit(main())
