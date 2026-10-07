#!/usr/bin/env python3
"""업종 수급 합산(``sector_flow.v1``) — 정본 ``investor_flows`` 그 세션 단면을 KIS 업종 분류로 합한다(DAT-29 ⓐ).

    python scripts/ops/data_jobs/sector_flow.py [--date YYYY-MM-DD] [--canonical-lake data/lake/canonical]
        [--env-file env/trade.env]

계산 = `scripts/run_eod_sector_flow.py` ``refresh_sector_flow`` 그대로. 이 작업은 실행 자리만 준다: 환경 파일은
producer 설정(`_common.producer_settings` — 계좌 키·토스·거래 플래그 이름을 뺀 것)으로만 넘긴다. KIS 는 업종 분류 캐시
(``kis_sector_master.json`` — 매일 07:40 갱신)가 없을 때 마스터 내려받기에만 쓴다(시세 키 ``KIS_QUOTE_*``).

읽기 = LIVE(지금 이전에 읽을 수 있게 된 행만 — 적재 + 15분). 정기 수집이 18:40 에 시작해 약 2,700 종목 × 0.35초 ≈ 16분이라
그날 단면은 19:10 전후부터 읽힌다 → 권장 일정 국장 평일 19:40 · 22:10(재시도). 그 세션이 아직 없으면 covered 0 →
기존 스냅샷을 덮지 않고 종료 2(다음 실행이 다시 한다). 출력 = ``data/observe/sector_flow_snapshot_KR.json``(금액 = 원,
``source_unit = KRW``). 판단 권한 0.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    run_job,
)

JOB = "sector_flow"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--date", default=None, help="대상 거래일 YYYY-MM-DD(기본 = 오늘 KST 완성일)")
    parser.add_argument("--canonical-lake", default="data/lake/canonical", help="investor_flows 가 있는 lake")
    parser.add_argument("--state-dir", default="data/state", help="logs · lock")
    return parser


def main(argv: list[str] | None = None, *, refresh=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)

    def body(log: JobLog) -> int:
        settings, reason = producer_settings(args.env_file)
        if reason is not None:
            log(f"[{JOB}] {reason}")
            return EXIT_USAGE
        run = refresh
        if run is None:
            from scripts.run_eod_sector_flow import refresh_sector_flow as run
        return run(
            settings,
            data_date=args.date,
            canonical_lake=args.canonical_lake,
            emit=lambda line: log(f"[{JOB}] {line}"),
        )

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
