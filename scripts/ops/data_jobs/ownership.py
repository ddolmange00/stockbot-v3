#!/usr/bin/env python3
"""지분 공시(RPT-N5 ``ownership.v1``)·희석 원장(RPT-N4 ``dilution.v1``, KR)·위험요소(RPT-N6 ``risk_factors.v1``) — 범위 종목의 받기 → 생산. Python 은 실행만 한다.

    python scripts/ops/data_jobs/ownership.py --market KR|US --env-file <env> [--data-root data]
        (--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json ... | --symbol 005930
         | --symbols-file <file>) [--fetch-only] [--deadline-ns N]
        [--surface-bin C:\\stock\\bin\\stock-surface.exe] [--filings-bin C:\\stock\\bin\\stock-filings.exe]
        [--compute-bin C:\\stock\\bin\\stock-analysis.exe] [--max-calls N]

1. 범위: ``stock-surface interest-symbols``(러너 보유 + 열린 후보 + 분석·리포트 요청 — 규칙의 유일한 읽기)가
   ``<data>/state/ownership/scope_<M>.txt`` 를 쓴다. 0 이 아니면 받지 않고 끝낸다(낡은 파일로 받지 않는다).
   그 위에 그 시장의 저장된 심층 분석 종목(분석 lake ``analysis_deep`` 의 현재 분석 — ``deep_index``)을 더한다
   (company_analysis 이관, 리드 6e 2026-10-15: 조립기의 지배구조 구획이 관심 범위 밖 분석 종목에서 비지 않게 — KR·US
   같은 깊이). 저장 분석을 못 읽으면 원인을 남기고 관심 범위만 받으며 실행은 부분(종료 4)이다.
   요청 한 종목(``--symbol``)이면 그 종목 하나를 ``scope_<M>_request.txt`` 에 쓰고 이 단계를 건너뛴다.
   호출자의 종목 목록(``--symbols-file`` — 회사 분석 배치 ``company_analysis.py`` US 가 조립 직전에 그 배치를 준다)이면
   그 파일을 그대로 범위로 쓰고 이 단계를 건너뛴다(요청과 같은 규칙, 이름 수만큼 받기 시간 상한을 늘린다).
2. 받기: ``stock-filings dart-ownership``(KR: elestock·majorstock 하루 한 번, hyslrSttus 2년) 다음
   ``dart-company``(KR: OpenDART 회사 개황 company.json — 없거나 30 일 넘은 회사만, company_analysis KR 신원) 다음
   ``dart-dilution``(KR: 사채 발행결정 2015 부터 · 살아 있는 회차의 조정·청구 공시) 다음
   ``dart-risk``(KR: 1년 안 최신 증권신고서의 투자위험요소, 없으면 최신 사업보고서의 위험관리 및 파생거래) ·
   ``sec-form4``(US: Form 4 2년, 없는 제출만) 다음 ``sec-10k``(US: 최신 10-K 의 Item 1A) 다음
   ``sec-documents``(US, T4.1: 회사 분석이 읽는 SEC 원문 — 최근 공시 12건 1차 문서·8-K/6-K 색인과 EX-99 ≤2,
   공급 양식 18·10-K/10-Q 4·Schedule 13D/G 40, lake ``sec_filings.v1`` 목록에서 한 번씩 → ``sec_documents.v1``·
   ``sec_schedule13.v1``; 받기 단계 시간 상한 5분 전에 스스로 멈추고 다음 실행이 잇는다).
   키는 env 파일에서 이름으로만 읽힌다(이 job 은 읽지 않는다).
   ``--deadline-ns N``(호출자가 이 job 을 끊기 전 시각 — ``company_analysis.py`` US 사전 수집): 받기 단계마다 시간 상한 =
   그 시각까지 남은 시간(생산 단계도 같다), sec-documents 는 그보다 :data:`STEP_MARGIN_S` 먼저 스스로 멈춘다. 남은 시간이
   :data:`MIN_STEP_S` 보다 짧으면 그 단계부터 시작하지 않고 부분(종료 3)으로 끝낸다 — 이 job 이 끊겨 하위 명령이
   남아 쓰는 일이 없다(10-24 17:43:18 끊긴 사전 수집의 sec-documents 가 14 분 더 ``sec_documents`` 에 썼다).
   받기가 중간에 멈춰도(종료 2) 받은 것은 남아 있으므로 생산은 돈다.
3. 생산: ``stock-analysis ownership --mode commit`` → ``ownership.v1`` · KR 은 ``dilution --mode commit`` → ``dilution.v1`` ·
   ``risk-factors --mode commit`` → ``risk_factors.v1``. US 의 위험요소·부문·거래상대는 시장 전체 business_reports job
   (``--market US``)이 10-K 원장 전체를 한 번 읽어 만든다 — 정기 실행은 다시 읽지 않는다. 요청 한 종목(``--symbol``)은
   기다리지 않게 ``risk-factors``·``segments``·``relations`` 까지 바로 만든다. ``--fetch-only`` 는 받기만 하고 생산을
   건너뛴다(회사 분석 조립기 ``stock-analysis company-us`` 는 받은 원문·Form 4 XML 을 직접 읽는다 — 분석을 기다리게 하는
   시장 전체 생산은 정기 실행과 요청 응답 뒤의 호출이 한다).

권장 일정: KR 매일 18:20 KST(장 마감 뒤, kis-consensus 18:10 다음) · US 매일 07:30 KST(뉴욕 마감 뒤).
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

JOB = "ownership"
DEFAULT_SURFACE_BIN = r"C:\stock\bin\stock-surface.exe"
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: 시장 → 받기 하위 명령(차례대로).
FETCH = {
    "KR": ("dart-ownership", "dart-company", "dart-dilution", "dart-risk"),
    "US": ("sec-form4", "sec-10k", "sec-documents"),
}
#: 스스로 멈출 시각(``--deadline-ns``)을 받는 받기 명령 — 받기 단계 시간 상한 5분 전
#: (받은 것은 남고 다음 실행이 잇는다).
DEADLINE_FETCH = frozenset({"sec-documents"})
#: 요청 한 종목(``--symbol``)이면 그 멈춤을 이만큼 뒤로 — 요청 job(``analysis_requests``)의 ownership 시간 상한
#: 900 s 안에 생산이 돌 몫을 남긴다(못 받은 것은 정기 실행이 잇는다).
REQUEST_DEADLINE_SECONDS = 240
#: ``--symbols-file`` 이면 둘째 이름부터 한 이름에 이만큼 더(정기 실행의 상한 ``fetch - 300`` 을 넘지 않는다).
LIST_DEADLINE_SECONDS_PER_NAME = 60
#: 시장 → 생산 하위 명령(차례대로) — 정기 실행.
PRODUCE = {"KR": ("ownership", "dilution", "risk-factors"), "US": ("ownership",)}
#: 요청 한 종목(``--symbol``)의 생산: US 는 받은 10-K 를 바로 위험요소·부문·거래상대로.
PRODUCE_REQUEST = {"KR": PRODUCE["KR"], "US": ("ownership", "risk-factors", "segments", "relations")}
TIMEOUTS = {"scope": 300, "fetch": 3600, "produce": 1800}
#: ``--deadline-ns`` 가 있으면 sec-documents 가 그 시각보다 이만큼 먼저 멈춘다(받은 것을 커밋하고 요약을 낼 몫).
STEP_MARGIN_S = 60
#: ``--deadline-ns`` 까지 이보다 덜 남았으면 다음 받기 단계를 시작하지 않는다.
MIN_STEP_S = 30


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="지분 공시(ownership.v1) 범위 받기 → 생산")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", required=True, help="DART_API_KEY(KR) · SEC_USER_AGENT(US) 가 든 env 파일")
    target = parser.add_mutually_exclusive_group()
    target.add_argument("--symbol", default=None, help="요청 한 종목(범위 읽기 생략)")
    target.add_argument("--symbols-file", default=None,
                        help="호출자의 종목 목록(한 줄 한 종목) — 그 파일이 범위(범위 읽기 생략)")
    parser.add_argument("--fetch-only", action="store_true", help="받기만(생산 생략)")
    parser.add_argument("--repo-root", default=str(rd.REPO))
    parser.add_argument("--runtime-state", action="append", default=[])
    parser.add_argument("--shadow-config", action="append", default=[])
    parser.add_argument("--surface-bin", default=DEFAULT_SURFACE_BIN)
    parser.add_argument("--filings-bin", default=DEFAULT_FILINGS_BIN)
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument("--max-calls", type=int, default=None)
    parser.add_argument("--deadline-ns", type=int, default=None,
                        help="호출자가 이 job 을 끊기 전 시각(UTC ns) — 받기 단계가 그 전에 끝난다")
    return parser


def stored_analysis_symbols(data_root: Path, market: str) -> list[str]:
    """그 시장의 저장된 심층 분석 종목(현재 분석의 신원만 — 문서 본문은 읽지 않는다)."""
    from stockbot.shared.analysis_lake import deep_index

    return [str(row["symbol"]) for row in deep_index(data_root / "lake" / "analysis", market)]


def widen_scope(symbols_file: Path, extra: list[str]) -> tuple[int, int]:
    """범위 파일에 ``extra`` 를 더해 다시 쓴다(관심 범위 순서 먼저, 겹침 제거) — (관심 범위 수, 더한 수)."""
    interest: list[str] = []
    if symbols_file.is_file():
        lines = symbols_file.read_text(encoding="utf-8").splitlines()
        interest = [line.strip() for line in lines if line.strip()]
    seen = set(interest)
    fresh = dict.fromkeys(symbol.strip() for symbol in extra)
    added = [symbol for symbol in fresh if symbol and symbol not in seen]
    text = "".join(f"{symbol}\n" for symbol in [*interest, *added])
    symbols_file.write_text(text, encoding="utf-8")
    return len(interest), len(added)


def run_step(command: list[str], step: str, log, timeout: float | None = None) -> int:
    """명령 한 번 — 출력은 job 로그로, 종료코드를 그대로 돌려준다(시간 초과·실행 실패 = -1). ``timeout`` = 이번 상한
    (기본 :data:`TIMEOUTS` 의 단계 상한)."""
    limit = TIMEOUTS[step] if timeout is None else timeout
    started = time.monotonic()
    try:
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=limit,
        )
    except subprocess.TimeoutExpired as exc:
        for line in rd.timed_out_lines(exc):
            log(line)
        log(f"{step}: 시간 초과({limit:.0f}s)")
        return -1
    except OSError as exc:
        log(f"{step}: 실행 실패 — {exc}")
        return -1
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    log(f"{step}: {Path(command[0]).name} {command[1]} exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
    return proc.returncode


def main(
    argv: list[str] | None = None,
    *,
    now: datetime | None = None,
    stored_symbols=stored_analysis_symbols,
) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    log = rd.JobLog(data_root, JOB, args.market, now or datetime.now(UTC))
    request = bool(args.symbol or args.symbols_file)
    binaries = (("filings", args.filings_bin),)
    binaries += () if args.fetch_only else (("compute", args.compute_bin),)
    binaries += () if request else (("surface", args.surface_bin),)
    for name, binary in binaries:
        if not Path(binary).is_file():
            log(f"실행 파일 없음({name}): {binary} — 배포 전에는 받지도 만들지도 않는다")
            return rd.EXIT_SOURCE
    scope_dir = data_root / "state" / "ownership"
    scope_dir.mkdir(parents=True, exist_ok=True)
    partial = False
    names = 1
    if args.symbol:
        symbols_file = scope_dir / f"scope_{args.market}_request.txt"
        symbols_file.write_text(args.symbol.strip() + "\n", encoding="utf-8")
    elif args.symbols_file:
        symbols_file = Path(args.symbols_file)
        try:
            lines = symbols_file.read_text(encoding="utf-8").splitlines()
        except OSError as exc:
            log(f"범위 파일을 읽지 못했다: {symbols_file} — {type(exc).__name__}")
            return rd.EXIT_USAGE
        names = max(sum(1 for line in lines if line.strip() and not line.startswith("#")), 1)
        log(f"scope: 호출자 목록 {symbols_file} {names}종목")
    else:
        if not args.runtime_state or not args.shadow_config:
            log("--runtime-state 와 --shadow-config 가 필요하다(또는 --symbol · --symbols-file)")
            return rd.EXIT_USAGE
        symbols_file = scope_dir / f"scope_{args.market}.txt"
        command = [args.surface_bin, "interest-symbols", "--repo-root", args.repo_root,
                   "--market", args.market, "--out", str(symbols_file)]  # fmt: skip
        for state in args.runtime_state:
            command += ["--runtime-state", state]
        for config in args.shadow_config:
            command += ["--shadow-config", config]
        code = run_step(command, "scope", log)
        if code != 0:
            log("범위를 읽지 못했다 — 지난 범위 파일로 받지 않고 끝낸다")
            return rd.EXIT_USAGE if code == 64 else rd.EXIT_SOURCE
        try:
            stored = stored_symbols(data_root, args.market)
        except Exception as exc:  # 관심 범위의 보호는 지킨다 — 저장 분석만 빠지고 원인이 남는다
            why = f"{type(exc).__name__}: {exc}"[:200]
            log(f"scope: 저장 분석 종목을 읽지 못했다 — 관심 범위만 받는다 ({why})")
            stored = []
            partial = True
        interest, added = widen_scope(symbols_file, stored)
        log(f"scope: 관심 {interest} + 저장 분석에서 더한 {added} = {interest + added}")
    for verb in FETCH[args.market]:
        limit = float(TIMEOUTS["fetch"])
        if args.deadline_ns is not None:
            left = (args.deadline_ns - time.time_ns()) / 1_000_000_000
            if left < MIN_STEP_S:
                log(f"{verb}: 마감까지 {max(left, 0):.0f}s — 시작하지 않는다(다음 실행이 잇는다)")
                partial = True
                continue
            limit = min(limit, left)
        command = [args.filings_bin, verb, "--data-root", str(data_root),
                   "--env-file", args.env_file, "--symbols-file", str(symbols_file)]  # fmt: skip
        if args.max_calls:
            command += ["--max-calls", str(args.max_calls)]
        if verb in DEADLINE_FETCH:
            scheduled = TIMEOUTS["fetch"] - 300
            budget = (
                min(REQUEST_DEADLINE_SECONDS + LIST_DEADLINE_SECONDS_PER_NAME * (names - 1), scheduled)
                if request
                else scheduled
            )
            deadline_ns = time.time_ns() + budget * 1_000_000_000
            if args.deadline_ns is not None:
                deadline_ns = min(deadline_ns, args.deadline_ns - int(STEP_MARGIN_S * 1_000_000_000))
            command += ["--deadline-ns", str(deadline_ns)]
        fetched = run_step(command, "fetch", log, timeout=limit)
        if fetched == 1:
            return rd.EXIT_USAGE
        if fetched == 3:
            return rd.EXIT_WRITE
        partial = partial or fetched != 0
    if args.fetch_only:
        return rd.EXIT_PARTIAL if partial else rd.EXIT_OK
    for verb in (PRODUCE_REQUEST if request else PRODUCE)[args.market]:
        limit = float(TIMEOUTS["produce"])
        if args.deadline_ns is not None:
            left = (args.deadline_ns - time.time_ns()) / 1_000_000_000
            if left < MIN_STEP_S:
                log(f"{verb}: 마감까지 {max(left, 0):.0f}s — 생산하지 않는다(다음 실행이 잇는다)")
                return rd.EXIT_PARTIAL
            limit = min(limit, left)
        produced = run_step(
            [args.compute_bin, verb, "--market", args.market, "--data-root", str(data_root),
             "--mode", "commit"],
            "produce",
            log,
            timeout=limit,
        )  # fmt: skip
        if produced != 0:
            return {1: rd.EXIT_USAGE, 3: rd.EXIT_WRITE}.get(produced, rd.EXIT_SOURCE)
    return rd.EXIT_PARTIAL if partial else rd.EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
