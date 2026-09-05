#!/usr/bin/env python3
"""SH-8.3 장마감 로컬 LLM 매매 회고 브리핑 — 배치 래퍼(워커 슬롯·수동 실행).

owner 요구(2026-07-22): 14b 는 실시간성이 없으니 장마감 후 배치로 당일 매매 복기·자가회고·owner
브리핑(코드/데이터/전략/운영 문제)을 생성한다. 입력은 전부 이미 디스크에 있는 사실
(trade_events-<date>.jsonl 청산·verdict 리포트·데이터 건강)만 쓰고 새 fetch 는 하지 않는다
(trade.learn.measurement.eod_review_brief 가 순수 조립기 — 이 래퍼는 "오늘 → 경로 + 휴장 가드"만).

**호출자(DK-18 S12-a2 현행)**: 분석 워커의 EOD 배치 슬롯
(``scripts/ops/stock_analysis_worker.py`` ``_EOD_REVIEW_BATCH``)이 평일·비휴장 ∧ 16:10 KST
(env ``EOD_REVIEW_SLOT_KST``) ∧ **그날 verdict 슬롯 완료** 뒤 이 ``main()`` 을 in-process 로
부른다(로컬 Ollama 단일 슬롯 경유). 거절 코호트가 verdict 산출물이라 그 전에 돌면 빈 입력이 되고,
이 트랙은 KIS/네트워크 미사용이라 improvement 의 30분 상한과 경합하지 않는다.
이 스크립트 전용 launchd plist 는 없다(macOS 배포 때도 만들지 않았다).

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
# repo root를 선삽입(호출자가 -m 아닌 파일 경로로 적재 — run_eod_verdict.py 동형).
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
    p.add_argument(
        "--log-root", default=str(_REPO / DATA_LEDGER_DIR),
        help="ledger 계층 루트(기본=저장소 data/ledger). 데스크가 DASHBOARD_LOG_DIR 로 원장을 "
             "옮긴 환경에서 워커 슬롯이 같은 파티션을 읽도록 넘긴다(cohort/digest 래퍼 동형)",
    )
    p.add_argument("--model", default=_DEFAULT_MODEL, help="Ollama 모델(기본=interpretation_brief SSOT)")
    args = p.parse_args(argv)

    date_str = args.date or datetime.now(_KST).strftime("%Y-%m-%d")
    ledger_partition_dir = Path(args.log_root) / args.mode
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
        return 0  # never-raise 계약과 정합 — 슬롯 재시도 폭주 방지
    print(
        f"eod_review_brief: {date_str} trade_count={brief.get('trade_count')} "
        f"asks={len(brief.get('owner_asks') or [])}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
