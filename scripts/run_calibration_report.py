#!/usr/bin/env python3
"""flow/11 ④ — 주간 캘리브레이션 리포트 (launchd/수동 래퍼·봇-off·측정 전용·읽기 전용).

장-오프타임에 RunMode 파티션의 ``trade_events`` 원장을 읽어 **전략별 net-R + 현 prior + owner 검토
판정**(``calibration_report_<date>.json``)을 같은 파티션에 생산한다. prior-first 학습 폐회로의 도구
절반 — 이 evidence 를 owner 가 검토한 뒤 레지스트리 prior 를 직접 갱신한다(가중 자동 flip 금지·원칙 G).

READ-ONLY(봇-off): 로컬 jsonl 읽기 + 리포트 파일 쓰기만. 어떤 프로덕션 상태·레지스트리·가중치도
수정하지 않는다. 네트워크/KIS/계좌/주문 무접촉(env guard 불요). trade_events 부재(휴장/무체결) → no-op
exit 0. legacy 단일 + ``trade_events-<date>.jsonl`` 파티션 전체를 span-read 해 누적 원장을 페어링하고,
``--days`` 로 진입일 기준 최근 N 일(asof 포함) 표본만 리포트에 집계한다.

수동 1회:
  .venv/bin/python scripts/run_calibration_report.py
  .venv/bin/python scripts/run_calibration_report.py --mode counterfactual --days 7 --date 2026-07-06
"""
from __future__ import annotations

import argparse
import sys
from datetime import date, datetime, timedelta
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 파일 경로 실행(launchd 가 `python scripts/run_calibration_report.py`)은 repo root 가 sys.path 에 없어
# engine import 가 실패 → repo root 선삽입(run_eod_cohort.py 선례).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.app.runtime.run_mode import (  # noqa: E402
    RunModeError,
    parse_mode,
    resolve_partition,
)
from stockbot.learning.exit_attribution.cohort_report import (  # noqa: E402
    read_trade_events_span,
    trade_event_partition_paths,
)
from stockbot.learning.measurement.calibration_report import build_calibration_report  # noqa: E402
from stockbot.markets.kr.calendar.market_session import (  # noqa: E402
    KST as _KST,
)
from stockbot.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR  # noqa: E402
from stockbot.shared.utils.atomic_json import utc_now_iso, write_json  # noqa: E402
from stockbot.shared.utils.provenance import current_git_sha, new_run_id  # noqa: E402


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="flow/11 ④ 주간 캘리브레이션 리포트 래퍼")
    p.add_argument(
        "--mode", default="counterfactual",
        help="RunMode 파티션(counterfactual=shadow 기본·또는 paper). 기본 counterfactual",
    )
    p.add_argument(
        "--date", default=None,
        help="asof_session 스탬프 YYYY-MM-DD(미지정=오늘 KST). 기간 상한",
    )
    p.add_argument(
        "--days", type=int, default=7,
        help="진입일 기준 최근 N 일(asof 포함)만 집계. 기본 7",
    )
    p.add_argument("--state-root", default=str(_REPO / DATA_STATE_DIR))
    p.add_argument("--log-root", default=str(_REPO / DATA_LEDGER_DIR))
    p.add_argument(
        "--out", default=None,
        help="리포트 출력 경로(미지정=<log_root>/<mode>/calibration_report_<date>.json)",
    )
    args = p.parse_args(argv)

    if args.days <= 0:
        print(f"--days must be a positive integer, got {args.days}")
        return 2

    try:
        mode = parse_mode(args.mode)
    except RunModeError as exc:
        print(f"invalid --mode {args.mode!r}: {exc}")
        return 2

    if args.date:
        try:
            asof_date = date.fromisoformat(args.date)
        except ValueError as exc:
            print(f"invalid --date {args.date!r}: {exc}")
            return 2
    else:
        asof_date = datetime.now(_KST).date()
    date_str = asof_date.isoformat()
    # 최근 N 일(asof 포함) = 진입일 >= asof - (days-1). ISO 날짜 문자열 비교(사전식=시간순).
    window_start = (asof_date - timedelta(days=args.days - 1)).isoformat()

    partition = resolve_partition(mode, state_root=args.state_root, log_root=args.log_root)
    paths = trade_event_partition_paths(partition.log_dir)
    if not paths:
        print(
            f"no trade_events for mode={mode.value} ({partition.log_dir}) — holiday/no-trades? skip"
        )
        return 0

    events, malformed = read_trade_events_span(partition.log_dir)
    report = build_calibration_report(
        events,
        mode=mode.value,
        asof_session=date_str,
        created_at=utc_now_iso(),
        run_id=new_run_id(),
        git_sha=current_git_sha(),
        window_start=window_start,
        window_end=date_str,  # 검수 MINOR: --date 상한 집행(backdated 재실행 시 asof 이후 진입 차단)
        malformed_events=malformed,
    )

    out_path = (
        Path(args.out) if args.out
        else partition.log_dir / f"calibration_report_{date_str}.json"
    )
    write_json(out_path, report)
    s = report["summary"]
    print(
        f"calibration report written: {out_path} "
        f"(window>={window_start} in_window={s['in_window_trades']} "
        f"main={s['main_bucket_trades']} relabel_pending={s['relabel_pending_trades']} "
        f"divergence={report['divergence']['count']} "
        f"fallback={report['fallback_shape']['count']}/{report['fallback_shape']['unresolved']})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
