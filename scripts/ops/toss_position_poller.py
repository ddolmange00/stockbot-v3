#!/usr/bin/env python3
"""Isolated Toss holdings poller — the only process that holds Toss credentials.

Thin by contract.  This process does exactly three things: drain the operator 최신화 marker,
run the credentialed read-only sync (``scripts.sync_toss_positions`` → redacted snapshot +
receipts), and hand the follow-up off to the keyless consumer
(``scripts/ops/toss_snapshot_consumer.py``) through one marker file.

Ledger/capital/surface work deliberately does **not** live here: importing the surface writer
(``scripts.refresh_stock_desk`` → ``stockbot.surface.surface_export``) pulled the whole trading
object graph — including ``stockbot.execution``/``stockbot.risk`` — into the one process that owns
broker credentials.  The split is enforced by
``tests/unit/test_process_boundary.py::test_toss_poller_is_a_thin_credentialed_process``.
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import httpx

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from scripts.sync_toss_positions import (  # noqa: E402
    load_process_config,
    run_sync_once,
)

from stockbot.shared.paths import (  # noqa: E402
    toss_followup_requests_dir,
    toss_refresh_requests_dir,
)
from stockbot.shared.utils.time_utils import utc_now  # noqa: E402
from stockbot.surface.surface_requests import (  # noqa: E402
    consume_requests,
    write_request,
)

_KST = ZoneInfo("Asia/Seoul")
_ET = ZoneInfo("America/New_York")
_LIVE_INTERVAL_SEC = 90.0
_IDLE_INTERVAL_SEC = 300.0
FOLLOWUP_SCHEMA = "toss_followup_request.v1"


def _session_live(now: datetime) -> bool:
    kst = now.astimezone(_KST)
    et = now.astimezone(_ET)
    kr_open = kst.weekday() < 5 and (
        (kst.hour, kst.minute) >= (8, 0) and (kst.hour, kst.minute) < (20, 0)
    )
    us_open = et.weekday() < 5 and (
        (et.hour, et.minute) >= (4, 0) and (et.hour, et.minute) < (20, 0)
    )
    return kr_open or us_open


def _interval(now: datetime) -> float:
    return _LIVE_INTERVAL_SEC if _session_live(now) else _IDLE_INTERVAL_SEC


def run_cycle(config, *, timeout: float, state_dir: Path) -> dict:
    """One credentialed GET cycle: snapshot + receipts, then queue the keyless follow-up.

    The marker carries the sync identity only — never a credential, never account data (the
    consumer re-reads the redacted snapshot and the durable event receipt itself).  A cycle that
    produced no new sync id leaves ``follow_up`` as the reason, not as a silent success.
    """
    with httpx.Client(timeout=timeout) as http:
        receipt = run_sync_once(config, http=http)
    sync_id = receipt.get("event_receipt_id")
    if receipt.get("status") != "SUCCEEDED" or not isinstance(sync_id, str):
        follow_up: str = "NOT_QUEUED"
        marker: str | None = None
    else:
        path = write_request(toss_followup_requests_dir(state_dir), {
            "schema_version": FOLLOWUP_SCHEMA,
            "sync_id": sync_id,
            "snapshot_id": receipt.get("snapshot_id"),
            "requested_at": utc_now().isoformat(),
        })
        follow_up, marker = "QUEUED", path.name
    return {
        "status": receipt.get("status"),
        "snapshot_id": receipt.get("snapshot_id"),
        "follow_up": follow_up,
        "follow_up_marker": marker,
    }


def loop(args: argparse.Namespace) -> int:
    config = load_process_config(
        env_file=args.env_file,
        salt_file=args.salt_file,
        account_seq=args.account_seq,
        state_dir=args.state_dir,
        ledger_dir=args.ledger_dir,
    )
    request_dir = toss_refresh_requests_dir(args.state_dir)
    request_dir.mkdir(parents=True, exist_ok=True)
    state_dir = Path(args.state_dir)
    due = 0.0
    while True:
        hits: list[bool] = []
        consume_requests(request_dir, lambda _payload, bucket=hits: bucket.append(True))
        now = utc_now()
        if hits or now.timestamp() >= due:
            try:
                result = run_cycle(config, timeout=args.timeout, state_dir=state_dir)
                print(json.dumps({"at": now.isoformat(), **result}, ensure_ascii=False), flush=True)
            except Exception as exc:
                print(json.dumps({
                    "at": now.isoformat(),
                    "status": "FAILED",
                    "failure_kind": type(exc).__name__,
                }, ensure_ascii=False), flush=True)
            due = now.timestamp() + _interval(now)
        time.sleep(1.0)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Isolated Toss holdings poller")
    parser.add_argument("--env-file", required=True)
    parser.add_argument("--salt-file", required=True)
    parser.add_argument("--account-seq", type=int, default=1)
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--ledger-dir", default="data/ledger")
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--once", action="store_true")
    args = parser.parse_args(argv)
    if args.once:
        config = load_process_config(
            env_file=args.env_file,
            salt_file=args.salt_file,
            account_seq=args.account_seq,
            state_dir=args.state_dir,
            ledger_dir=args.ledger_dir,
        )
        result = run_cycle(config, timeout=args.timeout, state_dir=Path(args.state_dir))
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("status") == "SUCCEEDED" else 1
    return loop(args)


if __name__ == "__main__":
    raise SystemExit(main())
