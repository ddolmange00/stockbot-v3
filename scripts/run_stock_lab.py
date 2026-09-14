#!/usr/bin/env python3
"""Run one already-persisted LAB request in this dedicated worker process."""
from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Sequence
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.run_experiment import ExperimentStore, run_experiment  # noqa: E402
from stockbot.markets.kr.sources.archive_daily_source import (  # noqa: E402
    DEFAULT_ARCHIVE_DB,
)
from stockbot.shared.contracts.experiment import (  # noqa: E402
    ExperimentKind,
    ExperimentRequest,
)
from stockbot.shared.utils.time_utils import utc_now_iso  # noqa: E402


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="STOCK DESK LAB experiment worker")
    parser.add_argument("--state-dir", type=Path, required=True)
    parser.add_argument("--experiment-id")
    parser.add_argument("--candidate", type=Path, action="append", default=[])
    parser.add_argument("--pit-cutoff")
    parser.add_argument("--strategy-revision")
    parser.add_argument("--scenario-revision")
    parser.add_argument("--manage-revision")
    parser.add_argument("--forward-days", type=int, default=20)
    parser.add_argument("--risk-budget-krw", type=float, default=1_000_000.0)
    # forward 봉의 유일 소스(네트워크·로그인 0). 기본값은 archive_daily_source 의 SSOT 상수를
    # 그대로 쓴다 — 경로 리터럴을 여기서 다시 선언하면 아카이브 이전 시 한쪽만 고쳐진다.
    parser.add_argument("--bars-archive", type=Path, default=DEFAULT_ARCHIVE_DB)
    args = parser.parse_args(argv)
    store = ExperimentStore(args.state_dir)
    if args.experiment_id:
        if args.candidate or args.pit_cutoff:
            parser.error("--experiment-id cannot be combined with --candidate/--pit-cutoff")
        request = store.request(args.experiment_id)
        if request is None:
            parser.error("experiment request not found")
    else:
        if not all((args.candidate, args.pit_cutoff, args.strategy_revision,
                    args.scenario_revision, args.manage_revision)):
            parser.error(
                "new experiment requires --candidate, --pit-cutoff, and all three revisions"
            )
        request = ExperimentRequest.new(
            kind=ExperimentKind.MANAGE_REPLAY,
            pit_cutoff=args.pit_cutoff,
            strategy_manifest={"revision": args.strategy_revision},
            scenario_manifest={"revision": args.scenario_revision},
            manage_manifest={"revision": args.manage_revision, "params": {}},
            dataset_paths=args.candidate,
            parameters={
                "forward_days": args.forward_days,
                "risk_budget_krw": args.risk_budget_krw,
                "market": "KR",
                # 봉 소스를 identity 에 넣는다: 다른 아카이브로 돌린 결과가 같은 experiment_id
                # 아래로 뭉개지면 재현 계약이 깨진다.
                "bars_archive": str(args.bars_archive),
            },
            requested_at_utc=utc_now_iso(),
        )
        store.submit(request)
    receipt = run_experiment(args.state_dir, request)
    print(json.dumps(receipt.to_dict(), ensure_ascii=False, sort_keys=True))
    return 0 if receipt.status.value == "COMPLETED" else 1


if __name__ == "__main__":
    raise SystemExit(main())
