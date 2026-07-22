#!/usr/bin/env python3
"""SH-8.3 장마감 로컬 LLM 매매 회고 브리핑 — launchd 래퍼(수동 실행 가능).

owner 요구(2026-07-22): 14b 는 실시간성이 없으니 장마감 후 배치로 당일 매매 복기·자가회고·owner
브리핑(코드/데이터/전략/운영 문제)을 생성한다. 입력은 전부 이미 디스크에 있는 사실
(trade_events-<date>.jsonl 청산·verdict 리포트·데이터 건강)만 쓰고 새 fetch 는 하지 않는다
(trade.learn.measurement.eod_review_brief 가 순수 조립기 — 이 래퍼는 "오늘 → 경로 + 휴장 가드"만).

**실행 시각**: verdict(16:00 KST)·digest(16:20)·improvement(16:40) 뒤 돌아야 한다 — 거절 코호트가
verdict 산출물이므로 그 전에 돌면 빈 입력이 된다. 권장 배치 = **16:10 KST**(verdict 뒤·digest
전 — 이 트랙은 KIS/네트워크 미사용이라 improvement 의 30분 네트워크 타임아웃과 경합할 이유가 없다).
⚠️ launchd plist 신설/활성화는 owner 승인 필요(대표님 승인 대기 — 이 스크립트는 준비만 하고
``scripts/launchd/``에 새 plist 를 만들지 않았다). 수동 1회는 아래로 실행.

수동 1회:
  .venv/bin/python scripts/run_eod_review.py
특정 날짜:
  .venv/bin/python scripts/run_eod_review.py --date 2026-07-21
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 스크립트 경로 실행은 repo root가 sys.path에 없어 trade 패키지 import가 실패 →
# repo root를 선삽입(launchd가 -m 아닌 파일 경로로 호출 — run_eod_verdict.py 동형).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from trade.learn.measurement.eod_review_brief import refresh_eod_review_brief  # noqa: E402
from trade.observe.market_context.interpretation_brief import _DEFAULT_MODEL  # noqa: E402
from trade.shared.market_session import KST as _KST  # noqa: E402 — O-6 리터럴 재선언 금지(SSOT)
from trade.shared.paths import DATA_LEDGER_DIR, eod_review_dir, verdict_reports_dir  # noqa: E402


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="SH-8.3 EOD 매매 회고 브리핑 래퍼")
    p.add_argument(
        "--date", default=None,
        help="대상 거래일 YYYY-MM-DD(미지정=오늘 KST). 원장=trade_events-<date>.jsonl",
    )
    p.add_argument(
        "--mode", default="counterfactual",
        help="ledger 파티션(기본 counterfactual=shadow — 다른 EOD 스크립트와 동형)",
    )
    p.add_argument("--model", default=_DEFAULT_MODEL, help="Ollama 모델(기본=interpretation_brief SSOT)")
    args = p.parse_args(argv)

    date_str = args.date or datetime.now(_KST).strftime("%Y-%m-%d")
    ledger_partition_dir = _REPO / DATA_LEDGER_DIR / args.mode
    out_dir = _REPO / eod_review_dir()
    out_dir.mkdir(parents=True, exist_ok=True)
    verdict_dir = _REPO / verdict_reports_dir()

    if not ledger_partition_dir.is_dir():
        print(f"no ledger partition for {args.mode} ({ledger_partition_dir}) — 봇 미가동? skip")
        return 0

    brief = refresh_eod_review_brief(
        out_dir, ledger_partition_dir, verdict_dir,
        date_str=date_str, model=args.model, progress_root=_REPO,
    )
    if brief is None:
        print(f"eod_review_brief: {date_str} 생성 실패(fail-soft) — 로그 확인")
        return 0  # never-raise 계약과 정합 — launchd 재시도 폭주 방지
    print(
        f"eod_review_brief: {date_str} trade_count={brief.get('trade_count')} "
        f"asks={len(brief.get('owner_asks') or [])}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
