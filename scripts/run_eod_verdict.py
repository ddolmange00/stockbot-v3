#!/usr/bin/env python3
"""Track2 EOD forward verdict — 장마감 후 오늘 premarket 코호트 자동 실행(launchd 래퍼).

오늘(KST) reject 파일의 premarket 코호트에 forward verdict를 매겨 over-filter 리포트를 생산한다.
verdict_runner는 순수 분석기(명시 파일 입력)라, "오늘 → 파일 경로 + 휴장 가드"만 이 래퍼가 맡는다.

- forward(오늘 일봉 high/low)는 15:30 KST 마감 후 완성 → launchd 16:00 KST 실행.
- git_sha는 `--infer-git-sha`로 파일의 premarket 코호트에서 추론(아침 스캔 후 커밋해도 정확).
- reject 파일 부재(휴장/주말) → no-op exit 0(에러 아님).
- read-only: KRX OHLCV 조회 + 리포트 파일 쓰기만(주문/계좌 무접촉 — 무 KIS·env guard 불요).

수동 1회:
  .venv/bin/python scripts/run_eod_verdict.py
특정 날짜:
  .venv/bin/python scripts/run_eod_verdict.py --date 2026-06-04
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 스크립트 경로 실행(`python scripts/run_eod_verdict.py`)은 repo root가 sys.path에 없어
# trade 패키지 import가 실패 → repo root를 선삽입(launchd가 -m 아닌 파일 경로로 호출).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from trade.learn.measurement.reject_tracker.verdict_runner import (  # noqa: E402
    main as verdict_main,
)
from trade.shared.paths import (  # noqa: E402
    candidates_dir,
    reject_records_dir,
    verdict_reports_dir,
)

_MARKET = "KR"
from trade.shared.market_session import KST as _KST  # noqa: E402 — O-6 리터럴 재선언 금지(SSOT)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="Track2 EOD verdict launchd 래퍼")
    p.add_argument(
        "--date", default=None,
        help="대상 거래일 YYYY-MM-DD(미지정=오늘 KST). reject 파일=KR_<date>.jsonl",
    )
    p.add_argument("--env-file", default=str(_REPO / "env" / "discord.env"))
    args = p.parse_args(argv)

    date_str = args.date or datetime.now(_KST).strftime("%Y-%m-%d")
    reject_file = _REPO / reject_records_dir() / f"{_MARKET}_{date_str}.jsonl"
    cands_file = _REPO / candidates_dir() / f"{_MARKET}_PREMARKET_{date_str}.json"
    out_dir = _REPO / verdict_reports_dir()
    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / f"{_MARKET}_eod_{date_str}.json"

    if not reject_file.exists():
        print(f"no reject file for {date_str} ({reject_file}) — holiday/weekend? skip")
        return 0

    verdict_argv = [
        "--reject-file", str(reject_file),
        "--infer-git-sha",
        "--env-file", args.env_file,
        "--market", _MARKET,
        "--out", str(out_file),
        "--log-json",
    ]
    if cands_file.exists():
        verdict_argv += ["--candidates-file", str(cands_file)]
    else:
        print(f"note: no candidates file {cands_file} — accepted_hit_rate=null")

    return verdict_main(verdict_argv)


if __name__ == "__main__":
    raise SystemExit(main())
