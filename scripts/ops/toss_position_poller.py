#!/usr/bin/env python3
"""Isolated Toss holdings poller — launch + interval + desk refresh marker.

Owns the only Toss credentials in this process.  Dashboard stays keyless and
writes a marker when the operator clicks 최신화.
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

from scripts.refresh_stock_desk import refresh_once  # noqa: E402
from scripts.sync_toss_positions import (  # noqa: E402
    load_process_config,
    run_sync_once,
)

from stockbot.portfolio.toss_account_ledger import (  # noqa: E402
    apply_position_events,
    freeze_pending_buy_scores,
    write_daily_pnl_sample,
)
from stockbot.shared.contracts.external_broker_snapshot import (  # noqa: E402
    ExternalBrokerSnapshot,
)
from stockbot.shared.paths import (  # noqa: E402
    toss_refresh_requests_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none  # noqa: E402
from stockbot.shared.utils.time_utils import utc_now  # noqa: E402
from stockbot.surface.surface_export import SurfaceWriterActiveError  # noqa: E402
from stockbot.surface.surface_requests import consume_requests  # noqa: E402

_KST = ZoneInfo("Asia/Seoul")
_ET = ZoneInfo("America/New_York")
_LIVE_INTERVAL_SEC = 90.0
_IDLE_INTERVAL_SEC = 300.0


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


def run_cycle(
    config, *, timeout: float, state_dir: Path, observe_dir: Path,
    ledger_dir: Path, learning_dir: Path,
) -> dict:
    with httpx.Client(timeout=timeout) as http:
        receipt = run_sync_once(config, http=http)
    raw = read_json_or_none(config.snapshot_path)
    snapshot = ExternalBrokerSnapshot.from_dict(raw) if isinstance(raw, dict) else None
    events = ()
    if snapshot is not None:
        events = apply_position_events(
            _events_from_latest_receipt(config.event_receipts_dir, receipt),
            state_dir=state_dir,
            observed_at=snapshot.observed_at,
        )
        write_daily_pnl_sample(
            snapshot, learning_dir=learning_dir, observed_at=snapshot.observed_at,
        )
        freeze_pending_buy_scores(state_dir, observe_dir=observe_dir)
        try:
            refresh_once(
                state_dir=state_dir,
                observe_dir=observe_dir,
                ledger_dir=ledger_dir,
                learning_dir=learning_dir,
                trade_mode="shadow",
            )
            refresh_status = "REFRESHED"
        except SurfaceWriterActiveError:
            refresh_status = "DEFERRED_ACTIVE_WRITER"
    else:
        refresh_status = "NO_SNAPSHOT"
    return {
        "status": receipt.get("status"),
        "snapshot_id": receipt.get("snapshot_id"),
        "follow_up": len(events),
        "surface_refresh": refresh_status,
    }


def _events_from_latest_receipt(receipts_dir: Path, attempt: dict) -> tuple:
    sync_id = attempt.get("event_receipt_id")
    if not isinstance(sync_id, str):
        return ()
    path = receipts_dir / f"{sync_id}.json"
    body = read_json_or_none(path)
    if not isinstance(body, dict) or not isinstance(body.get("events"), list):
        return ()
    return tuple(body["events"])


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
    dirs = {
        "state_dir": Path(args.state_dir),
        "observe_dir": Path(args.observe_dir),
        "ledger_dir": Path(args.ledger_dir),
        "learning_dir": Path(args.learning_dir),
    }
    due = 0.0
    while True:
        hits: list[bool] = []
        consume_requests(request_dir, lambda _payload, bucket=hits: bucket.append(True))
        now = utc_now()
        if hits or now.timestamp() >= due:
            try:
                result = run_cycle(config, timeout=args.timeout, **dirs)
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
    parser.add_argument("--learning-dir", default="data/learning")
    parser.add_argument("--observe-dir", default="data/observe")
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
        result = run_cycle(
            config,
            timeout=args.timeout,
            state_dir=Path(args.state_dir),
            observe_dir=Path(args.observe_dir),
            ledger_dir=Path(args.ledger_dir),
            learning_dir=Path(args.learning_dir),
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("status") == "SUCCEEDED" else 1
    return loop(args)


if __name__ == "__main__":
    raise SystemExit(main())
