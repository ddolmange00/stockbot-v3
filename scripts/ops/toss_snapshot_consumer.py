#!/usr/bin/env python3
"""Keyless consumer of the isolated Toss poller's snapshot — ledger, capital and desk refresh.

This process holds **no Toss credential and no order capability**.  It waits for the follow-up
markers the credentialed poller (``scripts/ops/toss_position_poller.py``) drops after a successful
GET-only sync, then re-reads the durable artefacts that sync already committed (redacted snapshot +
event receipt) and runs the follow-up that used to live inside the poller:

  entry reviews/scale-in counts → daily P&L sample → STR-1 capital snapshot + deposit event
  → pending-buy score freeze → desk surface rebuild.

Splitting it out is the point: the follow-up needs ``stockbot.surface.surface_export`` and the
portfolio/analysis graph, and none of that belongs in the one process that owns broker credentials
(``ARCHITECTURE.md`` §2, GPT-AUTO-CHECK-0011 P1).  Marker semantics are the shared best-effort-once
contract (``stockbot/surface/surface_requests.py``): a poisoned marker is dropped, never retried
forever — the next sync produces the next marker.
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from decimal import Decimal
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from scripts.refresh_stock_desk import refresh_once  # noqa: E402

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
    external_broker_snapshot_path,
    external_broker_sync_event_receipts_dir,
    toss_followup_requests_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none  # noqa: E402
from stockbot.shared.utils.time_utils import utc_now  # noqa: E402
from stockbot.surface.surface_export import SurfaceWriterActiveError  # noqa: E402
from stockbot.surface.surface_requests import consume_requests  # noqa: E402

_POLL_INTERVAL_SEC = 5.0
#: Analysis-job provenance for entry reviews this process opens (``toss_account_ledger``).  This
#: process — not the credentialed poller — is the one calling ``apply_position_events`` now that
#: the follow-up split out (ARCHITECTURE.md §2).
_ACTOR = "toss-snapshot-consumer"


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

    실패는 후속 사이클을 죽이지 않는다 — 자본 관측은 토스 동기화의 **부가 산출**이고, 여기서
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


def _events_from_receipts(receipts_dir: Path, sync_ids: tuple[str, ...]) -> tuple:
    """Durable events of the named syncs, in marker order. A missing/malformed receipt yields none.

    The producer already de-duplicates: ``TossPositionSync`` filters any ``event_id`` that another
    receipt recorded, so concatenating distinct receipts cannot double-count a position change.
    """
    events: list = []
    for sync_id in sync_ids:
        body = read_json_or_none(receipts_dir / f"{sync_id}.json")
        if isinstance(body, dict) and isinstance(body.get("events"), list):
            events.extend(body["events"])
    return tuple(events)


def run_followup(
    sync_ids: tuple[str, ...],
    *,
    snapshot_path: Path,
    event_receipts_dir: Path,
    state_dir: Path,
    observe_dir: Path,
    ledger_dir: Path,
    learning_dir: Path,
) -> dict:
    """Apply everything that depends on an already-committed Toss snapshot. No credential, no GET."""
    raw = read_json_or_none(snapshot_path)
    snapshot = ExternalBrokerSnapshot.from_dict(raw) if isinstance(raw, dict) else None
    events = ()
    # 스냅샷이 없으면 자본 축은 아예 돌지 않는다 — 그 사실을 사이클 요약에 **값으로** 남긴다
    # (아래 if 안에서만 만들면 스냅샷 부재 경로가 UnboundLocalError 로 후속을 죽인다).
    capital_status: dict = {"status": "NO_SNAPSHOT"}
    if snapshot is not None:
        events = apply_position_events(
            _events_from_receipts(event_receipts_dir, sync_ids),
            state_dir=state_dir,
            observed_at=snapshot.observed_at,
            actor=_ACTOR,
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
        "status": "APPLIED" if snapshot is not None else "NO_SNAPSHOT",
        "snapshot_id": None if snapshot is None else snapshot.snapshot_id,
        "syncs": len(sync_ids),
        "follow_up": len(events),
        "surface_refresh": refresh_status,
        "capital": capital_status,
    }


def drain_once(args: argparse.Namespace) -> dict | None:
    """Drain pending markers and run the follow-up once. ``None`` = nothing queued (idle)."""
    request_dir = toss_followup_requests_dir(args.state_dir)
    request_dir.mkdir(parents=True, exist_ok=True)
    sync_ids: list[str] = []

    def _collect(payload: dict) -> None:
        sync_id = payload.get("sync_id")
        if isinstance(sync_id, str) and sync_id and sync_id not in sync_ids:
            sync_ids.append(sync_id)

    consume_requests(request_dir, _collect)
    if not sync_ids:
        return None
    return run_followup(
        tuple(sync_ids),
        snapshot_path=external_broker_snapshot_path(args.state_dir),
        event_receipts_dir=external_broker_sync_event_receipts_dir(args.ledger_dir),
        state_dir=Path(args.state_dir),
        observe_dir=Path(args.observe_dir),
        ledger_dir=Path(args.ledger_dir),
        learning_dir=Path(args.learning_dir),
    )


def loop(args: argparse.Namespace) -> int:
    while True:
        now = utc_now()
        try:
            result = drain_once(args)
        except Exception as exc:
            result = {"status": "FAILED", "failure_kind": type(exc).__name__}
        if result is not None:
            print(json.dumps({"at": now.isoformat(), **result}, ensure_ascii=False), flush=True)
        time.sleep(_POLL_INTERVAL_SEC)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Keyless follow-up consumer for isolated Toss snapshots",
    )
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--ledger-dir", default="data/ledger")
    parser.add_argument("--learning-dir", default="data/learning")
    parser.add_argument("--observe-dir", default="data/observe")
    parser.add_argument("--once", action="store_true")
    args = parser.parse_args(argv)
    if args.once:
        result = drain_once(args)
        print(json.dumps(result or {"status": "IDLE"}, ensure_ascii=False))
        return 0 if result is None or result.get("status") != "FAILED" else 1
    return loop(args)


if __name__ == "__main__":
    raise SystemExit(main())
