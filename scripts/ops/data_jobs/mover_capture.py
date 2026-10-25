#!/usr/bin/env python3
"""놓친 급등주 포착 — 세션마다 급등 종목이 러너의 후보·감시·진입·보유 중 어디까지 갔고, 못 갔으면 왜인지
(TRADING-PIPELINE §16 B, 국장·미장 각각). Python 은 실행만 한다.

    python scripts/ops/data_jobs/mover_capture.py --market KR|US [--data-root data] [--sessions 3]
        [--runtime-state C:/stock/state ...] [--compute-bin C:\\stock\\bin\\stock-analysis.exe]

계산 = Rust ``stock-analysis capture`` (`rust/stock-analysis/src/capture.rs`, 측정 전용·매매 권한 0):

* 급등 = lake D1 수정주가 보기에서 전 세션 종가 대비 KR +15 % · US +20 % 이상 [U](KR ±30 % 한도 밖은
  설명 안 된 기업행위라 제외, 보기의 단절 뒤 세션도 제외 — 사유와 함께 로그).
* 단계 = 러너 상태 폴더 ``runtime.sqlite``(읽기 전용, 세대 29)의 그날 기록 — A·B 후보 행(``candidate_day``)·
  C·D 이름(``candidate_day_names``)·진입·청산 메모(``lot_note``)·lot 행(``position_state``) — NONE < CANDIDATE <
  WATCH < ENTRY < HELD. 진입 못 했으면 원인: C·D 등급(GRADE_NOT_ADMITTED) · 그날 C·D 로 내려감(GRADE_DROPPED) ·
  A·B 였지만 진입 없음(AB_NOT_ENTERED, 진입 안 한 이유는 기록하지 않음) · 후보가 아니면 장 전까지 봉의 셋업 판정
  (가장 가까운 셋업) · 그날 그 시장 기록 없음(RUNNER_NOT_RUNNING — 포착률 분모에서 뺀다).
* 출력 = 분석 lake ``mover_capture``(``market=<M>/date=<세션>``) — 검색식 포착률 측정(데스크 측정 화면은
  FIX-1025 E8 에서 퇴역). 같은 내용이면 새 세대를 쓰지 않으므로 최근 ``--sessions`` 개 세션을 매번 다시 잡는다
  (늦은 일봉 정정·늦게 닫힌 후보가 반영된다).

정산 = 마감 뒤 ``SETTLE_MINUTES`` 가 지난 세션만(그날 확정 일봉이 들어온 뒤). 계산기 실행 파일이 없으면(배포 전)
원천 실패로 끝낸다 — 숫자를 만들지 않는다.

권장 일정: 국장 19:10 KST(18:30 일봉 적재 뒤) · 미장 08:10 KST(미장 확정 일봉 뒤).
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

JOB = "mover_capture"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
DEFAULT_RUNTIME_STATE = "C:/stock/state"
#: stock-analysis exit codes → job exit codes (0 done · 1 usage · 2 input · 3 lake commit).
EXIT_OF = {0: rd.EXIT_OK, 1: rd.EXIT_USAGE, 2: rd.EXIT_SOURCE, 3: rd.EXIT_WRITE}
TIMEOUT_SECONDS = 1800
#: Minutes after the close before a session counts (its official daily bar is in).
SETTLE_MINUTES = {"KR": 180, "US": 180}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="놓친 급등주 포착(§16 B · 국장·미장)")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--sessions", type=int, default=3, help="다시 잡을 최근 정산 세션 수")
    parser.add_argument(
        "--runtime-state", action="append", default=None,
        help=f"러너 상태 폴더(runtime.sqlite 를 읽기만, 여러 번 가능 · 기본 {DEFAULT_RUNTIME_STATE})",
    )
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN, help="stock-analysis 실행 파일")
    return parser


def command_for(args: argparse.Namespace, data_root: Path, session: str) -> list[str]:
    command = [
        str(args.compute_bin), "capture", "--market", args.market, "--data-root", str(data_root),
        "--as-of", session, "--mode", "commit",
    ]
    for state in args.runtime_state or [DEFAULT_RUNTIME_STATE]:
        command += ["--runtime-state", str(state)]
    return command


def main(argv: list[str] | None = None, *, now: datetime | None = None, runner=subprocess.run) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    binary = Path(args.compute_bin)
    if not binary.is_file():
        log(f"계산기 없음: {binary} — stock-analysis capture 가 배포되기 전에는 측정하지 않는다")
        return rd.EXIT_SOURCE
    sessions = [
        day for day, _, _ in rd.completed_sessions(args.market, moment, settle_minutes=SETTLE_MINUTES[args.market])
    ][-max(args.sessions, 1):]
    if not sessions:
        log("정산된 세션 없음 — 잡을 것이 없다")
        return rd.EXIT_OK
    worst = rd.EXIT_OK
    for session in sessions:
        started = time.monotonic()
        try:
            proc = runner(
                command_for(args, data_root, session), capture_output=True, text=True, encoding="utf-8",
                errors="replace", check=False, timeout=TIMEOUT_SECONDS,
            )
        except subprocess.TimeoutExpired as exc:
            for line in rd.timed_out_lines(exc):
                log(line)
            log(f"{session} stock-analysis capture 시간 초과({TIMEOUT_SECONDS}s)")
            worst = max(worst, rd.EXIT_SOURCE)
            continue
        for line in (proc.stdout + proc.stderr).splitlines():
            log(line)
        log(f"{session} stock-analysis capture exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
        worst = max(worst, EXIT_OF.get(proc.returncode, rd.EXIT_SOURCE))
    return worst


if __name__ == "__main__":
    raise SystemExit(main())
