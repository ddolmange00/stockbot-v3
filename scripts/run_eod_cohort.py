#!/usr/bin/env python3
"""flow/10 D3 — EOD cohort 측정 리포트 (배치 래퍼·봇-off·측정 전용).

장-오프타임에 RunMode 파티션의 ``trade_events.jsonl`` 을 읽어 setup_archetype별 net-R 코호트 스냅샷
(``cohort_report_<date>.json``)을 같은 파티션에 생산한다. prior-first 루프의 측정 절반 —
이론 prior 로 채운 전략/가중 수치를 이 리포트의 shadow 성과로 조정한다(대표님 2026-07-02).

READ-ONLY(봇-off): 로컬 jsonl 읽기 + 리포트 파일 쓰기만. 네트워크/KIS/계좌/주문 무접촉(env guard 불요).
trade_events 부재(휴장/무체결) → no-op exit 0. D4 날짜파티션 후: legacy 단일 + ``trade_events-<date>.jsonl``
파티션 전체를 span-glob 해 *전체 누적*을 집계하고(swing CLOSE 가 다른 날 ENTRY 와 cross-file 페어링), ``--date``
는 asof 스냅샷 스탬프(파일명/메타)일 뿐.

호출자(DK-18 S12-a2 현행):
- **분석 워커 슬롯**(`scripts/ops/stock_analysis_worker.py` `_EOD_COHORT_BATCH`) — 현행 실행 경로.
  평일·비휴장 ∧ 03:00 KST(env `EOD_COHORT_SLOT_KST`) ∧ trade_events 원장 존재 시 KST 날짜당 1회
  이 `main()` 을 **in-process 로** 호출하고, 데스크와 같은 파티션 해석(`--state-root`/`--log-root`)을
  넘겨 `/api/cohort` 리더가 읽는 자리에 리포트를 남긴다.
- macOS launchd 잡(`scripts/launchd/com.stockbot.v3.trader.cohort.plist`) — 구 배포 환경 전용.

수동 1회:
  .venv/bin/python scripts/run_eod_cohort.py
  .venv/bin/python scripts/run_eod_cohort.py --mode counterfactual --date 2026-06-29
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 파일 경로 실행(`python scripts/run_eod_cohort.py` · 워커의 경로 적재)은 repo root 가 sys.path 에
# 없어 trade import 가 실패 → repo root 선삽입(run_eod_verdict.py 선례).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.app.runtime.run_mode import (  # noqa: E402
    RunModeError,
    parse_mode,
    resolve_partition,
)
from stockbot.learning.exit_attribution.cohort_report import (  # noqa: E402
    build_cohort_report,
    read_trade_events_span,
    trade_event_partition_paths,
)
from stockbot.markets.kr.calendar.market_session import (  # noqa: E402
    KST as _KST,
)
from stockbot.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR  # noqa: E402
from stockbot.shared.utils.atomic_json import utc_now_iso, write_json  # noqa: E402
from stockbot.shared.utils.provenance import current_git_sha, new_run_id  # noqa: E402


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="flow/10 D3 EOD cohort 리포트 배치 래퍼")
    p.add_argument(
        "--mode", default="counterfactual",
        help="RunMode 파티션(counterfactual=shadow 기본·또는 paper). 기본 counterfactual",
    )
    p.add_argument(
        "--date", default=None,
        help="asof_session 스탬프 YYYY-MM-DD(미지정=오늘 KST). 리포트는 누적 원장 전체를 집계",
    )
    p.add_argument("--state-root", default=str(_REPO / DATA_STATE_DIR))
    p.add_argument("--log-root", default=str(_REPO / DATA_LEDGER_DIR))
    p.add_argument("--shrinkage-k", type=float, default=10.0)
    p.add_argument(
        "--out", default=None,
        help="리포트 출력 경로(미지정=<log_root>/<mode>/cohort_report_<date>.json)",
    )
    args = p.parse_args(argv)

    try:
        mode = parse_mode(args.mode)
    except RunModeError as exc:
        print(f"invalid --mode {args.mode!r}: {exc}")
        return 2

    date_str = args.date or datetime.now(_KST).strftime("%Y-%m-%d")
    partition = resolve_partition(mode, state_root=args.state_root, log_root=args.log_root)
    # D4: legacy 단일 + 날짜파티션 span. 전체 누적 원장 집계(swing CLOSE 가 다른 날 ENTRY 와 cross-file 페어링).
    paths = trade_event_partition_paths(partition.log_dir, include_comparison_arms=True)

    if not paths:
        print(
            f"no trade_events for mode={mode.value} ({partition.log_dir}) — holiday/no-trades? skip"
        )
        return 0

    events, malformed = read_trade_events_span(
        partition.log_dir, include_comparison_arms=True,
    )
    report = build_cohort_report(
        events,
        mode=mode.value,
        asof_session=date_str,
        created_at=utc_now_iso(),
        run_id=new_run_id(),
        git_sha=current_git_sha(),
        shrinkage_k=args.shrinkage_k,
        malformed_events=malformed,
    )

    out_path = Path(args.out) if args.out else partition.log_dir / f"cohort_report_{date_str}.json"
    write_json(out_path, report)
    s = report["summary"]
    print(
        f"cohort report written: {out_path} "
        f"(trades={s['total_trades']} closed={s['closed_trades']} "
        f"eligible={s['eligible_trades']} cohorts={s['cohort_count']} "
        f"malformed={s['malformed_events_skipped']})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
