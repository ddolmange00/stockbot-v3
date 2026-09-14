#!/usr/bin/env python3
"""Process one durable EVALUATE_SCENARIOS request without network or order capability."""
from __future__ import annotations

import argparse
import json
import sys
from datetime import UTC, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.analysis.evaluate_scenarios_jobs import (  # noqa: E402
    ScenarioEvaluationJobStore,
    run_scenario_evaluation_job,
)
from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir  # noqa: E402
from stockbot.shared.utils.env_loader import load_env  # noqa: E402
from stockbot.surface.surface_export import export_surface_snapshot  # noqa: E402


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Process one fail-closed STOCK DESK scenario evaluation request"
    )
    parser.add_argument("--env-file", default="env/trade.env")
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--request-id")
    target.add_argument("--next-pending", action="store_true")
    parser.add_argument(
        "--completed-at",
        help="aware ISO-8601 completion time; defaults to current UTC",
    )
    args = parser.parse_args(argv)

    settings = load_env(args.env_file)
    state_dir = resolve_state_dir(settings)
    observe_dir = resolve_observe_dir(settings)
    request_id = args.request_id
    if args.next_pending:
        pending = ScenarioEvaluationJobStore(state_dir).pending()
        if not pending:
            print(json.dumps({
                "schema_version": "scenario_evaluation_worker.v1",
                "status": "EMPTY",
                "detail": "no pending EVALUATE_SCENARIOS jobs",
                "order_calls": 0,
            }, ensure_ascii=False, sort_keys=True))
            return 0
        request_id = pending[0].request_id
    assert request_id is not None
    completed_at = args.completed_at or datetime.now(UTC).isoformat()
    result = run_scenario_evaluation_job(
        state_dir,
        observe_dir,
        request_id=request_id,
        completed_at=completed_at,
    )
    export_surface_snapshot(settings, allow_network_enrichment=False)
    payload = {**result.to_dict(), "order_calls": 0}
    print(json.dumps(payload, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
