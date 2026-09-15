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
from decimal import Decimal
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

from stockbot.markets.kr.sources.night_market import (  # noqa: E402
    USDKRW_YAHOO_SYMBOL,
    fetch_yahoo_quotes,
)
from stockbot.portfolio.toss_account_ledger import (  # noqa: E402
    apply_position_events,
    detect_capital_flow,
    freeze_pending_buy_scores,
    load_capital_snapshots,
    load_toss_orders,
    record_capital_flow,
    write_capital_snapshot,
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
    # 스냅샷이 없으면 자본 축은 아예 돌지 않는다 — 그 사실을 사이클 요약에 **값으로** 남긴다
    # (아래 if 안에서만 만들면 스냅샷 부재 경로가 UnboundLocalError 로 폴 사이클을 죽인다).
    capital_status: dict = {"status": "NO_SNAPSHOT"}
    if snapshot is not None:
        events = apply_position_events(
            _events_from_latest_receipt(config.event_receipts_dir, receipt),
            state_dir=state_dir,
            observed_at=snapshot.observed_at,
        )
        write_daily_pnl_sample(
            snapshot, learning_dir=learning_dir, observed_at=snapshot.observed_at,
        )
        capital_status = _record_capital(
            snapshot, state_dir=state_dir, learning_dir=learning_dir,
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
        "capital": capital_status,
    }


def _usdkrw_or_none(snapshot: ExternalBrokerSnapshot) -> tuple[Decimal | None, str | None]:
    """USD 예수금이 실제로 있을 때만 USD/KRW 를 1콜 조회한다(원화 전용 계좌는 네트워크 0).

    판독 SSOT = ``markets.kr.sources.night_market``(US 선물·VIX·GDR 과 같은 경로). 실패는
    ``(None, None)`` — 환산 보류 사유는 ``build_capital_snapshot`` 이 스냅샷에 적는다.
    """
    cash_usd = getattr(snapshot.cash, "usd", None) if snapshot.cash is not None else None
    if cash_usd is None or cash_usd == 0:
        return None, None
    try:
        rows = fetch_yahoo_quotes(((USDKRW_YAHOO_SYMBOL, "USD/KRW"),))
    except Exception:
        return None, None
    for row in rows:
        if not isinstance(row, dict) or row.get("symbol") != USDKRW_YAHOO_SYMBOL:
            continue
        rate = row.get("current")
        if isinstance(rate, (int, float)) and not isinstance(rate, bool) and rate > 0:
            as_of = row.get("market_time_utc")
            return Decimal(str(rate)), (as_of if isinstance(as_of, str) and as_of else None)
    return None, None


def _record_capital(
    snapshot: ExternalBrokerSnapshot, *, state_dir: Path, learning_dir: Path,
) -> dict:
    """STR-1: 오늘 자 실계좌 NAV 스냅샷 영속 + 전일 대비 입금/출금 사건 1건(멱등).

    실패는 폴 사이클을 죽이지 않는다 — 자본 관측은 토스 동기화의 **부가 산출**이고, 여기서
    raise 하면 이미 성공한 스냅샷·이벤트 처리까지 FAILED 로 보고된다.
    """
    try:
        rate, as_of = _usdkrw_or_none(snapshot)
        _, capital = write_capital_snapshot(
            snapshot,
            learning_dir=learning_dir,
            observed_at=snapshot.observed_at,
            usdkrw=rate,
            usdkrw_as_of=as_of,
        )
        today = str(capital.get("kst_date"))
        previous = next(
            (
                row for row in reversed(load_capital_snapshots(learning_dir))
                if str(row.get("kst_date")) < today
            ),
            None,
        )
        flow, flow_reason = detect_capital_flow(
            previous, capital, orders=load_toss_orders(state_dir, limit=2000),
        )
        recorded = bool(flow) and record_capital_flow(flow, learning_dir=learning_dir)
        return {
            "status": capital.get("status"),
            "nav_krw": capital.get("nav_krw"),
            "flow": None if flow is None else flow.get("kind"),
            "flow_recorded": recorded,
            # 사건이 왜 없는지(결제일 결측·환전 보류·임계 미만)를 사이클 요약에 남긴다 —
            # "탐지 0"과 "판정 불가"를 구분하지 못하면 막힌 상태가 정상으로 보인다.
            "flow_reason": flow_reason,
        }
    except Exception as exc:
        return {"status": "FAILED", "failure_kind": type(exc).__name__}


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
