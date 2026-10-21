#!/usr/bin/env python3
"""재무제표 원장(RPT-N1 ``statements.v1``) — 받기 → 생산. Python 은 실행만 한다.

    python scripts/ops/data_jobs/statements.py --market KR|US --env-file <env> [--data-root data]
        [--filings-bin C:\\stock\\bin\\stock-filings.exe] [--compute-bin C:\\stock\\bin\\stock-analysis.exe]
        [--max-calls N]

1. 받기: KR ``stock-filings dart-statements`` — 분석 lake provider_cache(``source=dart``)에 없는 OpenDART 전체
   재무제표(``fnlttSinglAcntAll``)·자기주식 현황, 마감이 가까운 것부터(최근 8분기 → 2019). 한 번에 ``--max-calls``
   (기본 8,000 — 키의 하루 20,000 을 지분·사업보고서·공시 목록 job 과 나눠 쓴다) — 첫 회는 며칠에 나뉜다(상한 도달 =
   정상 종료, 다음 실행이 잇는다). US ``stock-filings sec-facts`` — 최근 양식 색인에 정기보고서가 뜬 제출사·한 번도
   읽지 않은 제출사·오래된 제출사의 SEC companyfacts → 분석 ``sec_facts.v1``. 키(``DART_API_KEY`` · ``SEC_USER_AGENT``)는
   env 파일에서 이름으로만 읽힌다(이 job 은 읽지 않는다). 받기가 중간에 멈춰도(종료 2) 받은 것은 남아 있으므로 생산은
   돈다.
2. 생산: ``stock-analysis statements --market <M> --mode commit`` → ``statements.v1``(네트워크 없음) — 1단 밸류에이션
   (``valuation::basis``)·리포트 재무 절·데스크가 읽는다.

권장 일정(리드 6e 2026-10-15): KR 매일 20:20 KST(장 마감 뒤, 공시 목록 job 19:40 다음) · US 매일 06:00 KST(뉴욕
마감 뒤, 지분 job US 07:30 의 SEC 읽기보다 먼저 — SEC 공용 속도를 겹쳐 쓰지 않게).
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

JOB = "statements"
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: 시장 → 받기 하위 명령.
FETCH = {"KR": "dart-statements", "US": "sec-facts"}
#: 시장 → 한 실행의 기본 호출 상한.
MAX_CALLS = {"KR": 8_000, "US": 6_000}
TIMEOUTS = {"fetch": 7200, "produce": 1800}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="재무제표 원장(statements.v1) 받기 → 생산")
    parser.add_argument("--market", default="KR", choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--env-file", required=True, help="DART_API_KEY(KR) · SEC_USER_AGENT(US) 가 든 env 파일"
    )
    parser.add_argument("--filings-bin", default=DEFAULT_FILINGS_BIN)
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument("--max-calls", type=int, default=None)
    return parser


def run_step(command: list[str], step: str, log) -> int:
    """명령 한 번 — 출력은 job 로그로, 종료코드를 그대로 돌려준다(시간 초과·실행 실패 = -1)."""
    started = time.monotonic()
    try:
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=TIMEOUTS[step],
        )
    except subprocess.TimeoutExpired as exc:
        for line in rd.timed_out_lines(exc):
            log(line)
        log(f"{step}: 시간 초과({TIMEOUTS[step]}s)")
        return -1
    except OSError as exc:
        log(f"{step}: 실행 실패 — {exc}")
        return -1
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    took = time.monotonic() - started
    log(f"{step}: {Path(command[0]).name} {command[1]} exit={proc.returncode} ({took:.1f}s)")
    return proc.returncode


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    log = rd.JobLog(data_root, JOB, args.market, now or datetime.now(UTC))
    for name, binary in (("filings", args.filings_bin), ("compute", args.compute_bin)):
        if not Path(binary).is_file():
            log(f"실행 파일 없음({name}): {binary} — 배포 전에는 받지도 만들지도 않는다")
            return rd.EXIT_SOURCE
    max_calls = args.max_calls or MAX_CALLS[args.market]
    command = [
        args.filings_bin,
        FETCH[args.market],
        "--data-root",
        str(data_root),
        "--env-file",
        args.env_file,
        "--max-calls",
        str(max_calls),
    ]
    fetched = run_step(command, "fetch", log)
    if fetched == 1:
        return rd.EXIT_USAGE
    if fetched == 3:
        return rd.EXIT_WRITE
    partial = fetched != 0
    produce = [args.compute_bin, "statements", "--market", args.market]
    produce += ["--data-root", str(data_root), "--mode", "commit"]
    produced = run_step(produce, "produce", log)
    if produced != 0:
        return {1: rd.EXIT_USAGE, 3: rd.EXIT_WRITE}.get(produced, rd.EXIT_SOURCE)
    return rd.EXIT_PARTIAL if partial else rd.EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
