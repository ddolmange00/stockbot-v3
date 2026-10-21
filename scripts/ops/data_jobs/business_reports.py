#!/usr/bin/env python3
"""사업보고서·10-K 원장(RPT-N8) — 시장 전 종목의 최신 사업보고서(KR)·10-K(US) 받기 → 거래상대·부문·위험요소 생산.
Python 은 실행만 한다.

    python scripts/ops/data_jobs/business_reports.py --market KR|US --env-file <env> [--data-root data]
        [--filings-bin C:\\stock\\bin\\stock-filings.exe] [--compute-bin C:\\stock\\bin\\stock-analysis.exe]
        [--max-calls N] [--max-mb M]

1. 받기: ``stock-filings dart-business`` — DART 고유번호가 있는 전 종목(시장 전체 — 관계 지도는 러너 관심 종목만으로는
   그릴 수 없다)의 최신 사업보고서 중 아직 없는 것, 최신 접수부터. 사업의 내용 2·3·4절·태그 달린 영업부문 표·표지·
   위험관리 절만 남긴다. 분기 목록은 끝난 분기만 보관, 법인 사전은 한 주에 한 번. 한 번에 ``--max-calls`` 호출·
   ``--max-mb`` MB 까지 — 첫 회는 며칠에 나뉜다(상한 도달 = 정상 종료, 다음 실행이 잇는다). 키는 env 파일에서
   이름으로만 읽힌다(이 job 은 읽지 않는다). 받기가 중간에 멈춰도(종료 2) 받은 것은 남아 있으므로 생산은 돈다.
   US 는 ``stock-filings sec-10k --all`` — SEC 의 CIK 가 있는 전 제출사(시장 전체) 중 하루 양식 색인에 새
   10-K 가 있거나, 한 번도 묻지 않았거나, 오래된 제출사의 최신 10-K: Item 1A·부문 XBRL·고객/공급사 집중 XBRL
   (재무제표가 연차보고서 첨부에 있으면 그 문서까지)만 잘라 남긴다. 제출사마다 ``tenkcik_<cik>`` 물음 기록.
   SEC 공유 속도(초당 10회), 한 번에 ``--max-calls`` 요청·``--max-mb`` MB — 첫 회는 며칠에 나뉜다.
2. 생산: ``stock-analysis relations --market <M> --mode commit`` → canonical ``relations.v1``
   (KR ``source=dart_business_table`` · US ``source=sec_xbrl_concentration``) · ``segments --market <M>``
   → canonical ``segments.v1`` (KR ``dart_note_xbrl`` · US ``sec_xbrl_segments``) · ``risk-factors --market <M>``
   → ``risk_factors.v1``(KR 받기가 남긴 위험관리 절 포함 · US Item 1A).

권장 일정: KR 매일 19:00 KST(지분 job 18:20 다음, 장 마감 뒤 — canonical lake 를 쓴다) · US 매일 08:30 KST
(지분 job US 07:30 의 범위 sec-10k 가 끝난 뒤 — 같은 10-K 버킷을 겹쳐 쓰지 않게).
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

JOB = "business_reports"
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: 시장 → 받기 명령(하위 명령과 시장 전체 표지).
FETCH = {"KR": ("dart-business",), "US": ("sec-10k", "--all")}
#: 생산 하위 명령(차례대로, 두 시장 같음).
PRODUCE = ("relations", "segments", "risk-factors")
TIMEOUTS = {"fetch": 7200, "produce": 1800}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="사업보고서·10-K 원장(relations·segments·risk_factors) 받기 → 생산")
    parser.add_argument("--market", default="KR", choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", required=True, help="DART_API_KEY(KR) · SEC_USER_AGENT(US) 가 든 env 파일")
    parser.add_argument("--filings-bin", default=DEFAULT_FILINGS_BIN)
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument("--max-calls", type=int, default=None)
    parser.add_argument("--max-mb", type=int, default=None)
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
    log(f"{step}: {Path(command[0]).name} {command[1]} exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
    return proc.returncode


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    log = rd.JobLog(data_root, JOB, args.market, now or datetime.now(UTC))
    for name, binary in (("filings", args.filings_bin), ("compute", args.compute_bin)):
        if not Path(binary).is_file():
            log(f"실행 파일 없음({name}): {binary} — 배포 전에는 받지도 만들지도 않는다")
            return rd.EXIT_SOURCE
    verb, *mode = FETCH[args.market]
    command = [args.filings_bin, verb, "--data-root", str(data_root), "--env-file", args.env_file, *mode]
    if args.max_calls:
        command += ["--max-calls", str(args.max_calls)]
    if args.max_mb:
        command += ["--max-mb", str(args.max_mb)]
    fetched = run_step(command, "fetch", log)
    if fetched == 1:
        return rd.EXIT_USAGE
    if fetched == 3:
        return rd.EXIT_WRITE
    partial = fetched != 0
    for verb in PRODUCE:
        produced = run_step(
            [args.compute_bin, verb, "--market", args.market, "--data-root", str(data_root), "--mode", "commit"],
            "produce",
            log,
        )
        if produced != 0:
            return {1: rd.EXIT_USAGE, 3: rd.EXIT_WRITE}.get(produced, rd.EXIT_SOURCE)
    return rd.EXIT_PARTIAL if partial else rd.EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
