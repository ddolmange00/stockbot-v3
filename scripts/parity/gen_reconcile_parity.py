"""Generate rust/stock-execution/tests/fixtures/reconcile_parity.json.

Runs the Python originals -- stockbot/execution/order_reconciler.classify and
stockbot/execution/position_ownership.classify_holdings -- over a fixed input
grid, records their MEASURED output, and maps each row into the Rust vocabulary
with a declared mapping table. Rows where the Rust port deliberately answers
differently carry a non-null "delta" saying why.

Run from the repo root:
    .venv/Scripts/python.exe scripts/parity/gen_reconcile_parity.py
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

# The repo root is this file's grandparent (scripts/parity/<this file>), so the
# script runs from any working directory. An explicit root may be passed as
# argv[1] to regenerate against another checkout.
REPO_ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT))

from stockbot.execution.brokers.broker_order_view import (  # noqa: E402
    BrokerOrderStatus,
    BrokerOrderView,
)
from stockbot.execution.brokers.shadow_broker import OrderType, Side  # noqa: E402
from stockbot.execution.order_reconciler import classify  # noqa: E402
from stockbot.execution.order_state_machine import OrderRecord, OrderState  # noqa: E402
from stockbot.execution.position_ownership import classify_holdings  # noqa: E402
from stockbot.shared.kis.order_records import Holding  # noqa: E402

OUT = REPO_ROOT / "rust" / "stock-execution" / "tests" / "fixtures" / "reconcile_parity.json"

# ── vocabulary map (Python -> Rust) ──────────────────────────────────────────

LOCAL_STATE = {
    OrderState.CREATED: "INTENT",
    OrderState.PENDING_SUBMIT: "SUBMITTED",
    OrderState.ACKNOWLEDGED: "ACK",
    OrderState.PARTIALLY_FILLED: "PARTIAL",
    OrderState.PENDING_CANCEL: "PENDING_CANCEL",
    OrderState.FILLED: "FILLED",
    OrderState.CANCELLED: "CANCELLED",
    OrderState.REJECTED: "REJECTED",
    OrderState.UNKNOWN: "UNKNOWN_RECOVERY",
}
# Python locals with no word in the ten-state V3 vocabulary; excluded from the
# grid rather than collapsed onto a neighbouring state.
LOCAL_STATE_UNMAPPED = {
    OrderState.PENDING_REPLACE: "V3 has no replace-in-flight state",
    OrderState.REPLACED: "V3 has no replace-confirmed state",
    OrderState.EXPIRED: "V3 folds expiry into CANCELLED; as a LOCAL state it would be ambiguous",
    OrderState.FAILED_SAFE_MODE: "halt lives in the kill switch, not in the order state",
}

BROKER_STATUS = {
    BrokerOrderStatus.LIVE: ("ACK", None),
    BrokerOrderStatus.PARTIALLY_FILLED: ("PARTIAL", None),
    BrokerOrderStatus.FILLED: ("FILLED", None),
    BrokerOrderStatus.CANCELLED: ("CANCELLED", "CANCEL_REPORTED"),
    BrokerOrderStatus.EXPIRED: ("CANCELLED", "EXPIRY_REPORTED"),
    BrokerOrderStatus.REJECTED: ("REJECTED", None),
    BrokerOrderStatus.UNKNOWN: ("UNKNOWN_RECOVERY", None),
}

CAUSE = {
    "none": None,
    "broker_ahead_fill": "BROKER_AHEAD_FILL",
    "broker_terminal": "BROKER_TERMINAL",
    "broker_filled": "BROKER_FILLED",
    "local_ahead_of_broker": "LOCAL_AHEAD_OF_BROKER",
    "qty_over_order": "QTY_OVER_ORDER",
    "missing_at_broker": "MISSING_AT_BROKER",
    "orphan_at_broker": "ORPHAN_AT_BROKER",
    "status_contradiction": "STATUS_CONTRADICTION",
    "terminal_contradiction": "TERMINAL_CONTRADICTION",
    "price_unavailable": "PRICE_UNAVAILABLE",
    "broker_unknown": "BROKER_UNKNOWN",
    "awaiting_resolution": "AWAITING_RESOLUTION",
}

# Python outcome+cause -> Rust ReconcileState.
DIVERGED_STATE = {
    "local_ahead_of_broker": "DIVERGED_UNKNOWN",
    "qty_over_order": "DIVERGED_UNKNOWN",
    "broker_unknown": "DIVERGED_UNKNOWN",
    "missing_at_broker": "DIVERGED_UNKNOWN",
    "orphan_at_broker": "DIVERGED_KNOWN",
    "status_contradiction": "DIVERGED_KNOWN",
    "price_unavailable": "DIVERGED_KNOWN",
    "terminal_contradiction": "MANUAL_INTERVENTION_REQUIRED",
    "awaiting_resolution": "RECOVERING",
}

SCALE = 2
BASE_NS = 1_700_000_000_000_000_000
LAG_NS = 5_000_000_000

INSTRUMENT = "005930"
ORDER_ID = "ord-0001"
INTENT_ID = "int-0001"


def price_obj(value: float | None) -> dict | None:
    if value is None:
        return None
    raw = round(value * (10 ** SCALE))
    return {"raw": raw, "scale": SCALE}


def local_record(state: OrderState, order_qty: int, cum: int, avg: float | None) -> OrderRecord:
    return OrderRecord(
        order_id=ORDER_ID,
        run_id="run-0001",
        symbol=INSTRUMENT,
        side=Side.BUY,
        order_type=OrderType.LIMIT,
        order_qty=order_qty,
        limit_price=100.0,
        state=state,
        cum_filled_qty=cum,
        avg_fill_price=avg,
        created_at_utc="2026-09-21T00:00:00Z",
        updated_at_utc="2026-09-21T00:00:01Z",
    )


def broker_view(status: BrokerOrderStatus, filled: int, avg: float | None) -> BrokerOrderView:
    return BrokerOrderView(
        order_id=ORDER_ID,
        symbol=INSTRUMENT,
        side=Side.BUY,
        status=status,
        filled_qty=filled,
        avg_fill_price=avg,
    )


def rust_expected(state: OrderState | None, order_qty: int, cum: int) -> dict | None:
    if state is None:
        return None
    return {
        "intent_id": INTENT_ID,
        "order_id": ORDER_ID,
        "instrument": INSTRUMENT,
        "side": "BUY",
        "state": LOCAL_STATE[state],
        "cumulative_filled": cum,
        "remaining": order_qty - cum,
        "revision": 1,
        "expected_at_ns": BASE_NS,
    }


def rust_observed(
    status: BrokerOrderStatus | None, order_qty: int, filled: int, avg: float | None
) -> dict | None:
    if status is None:
        return None
    code, termination = BROKER_STATUS[status]
    terminal = code in ("FILLED", "CANCELLED", "REJECTED")
    remaining = 0 if terminal else max(order_qty - filled, 0)
    return {
        "order_id": ORDER_ID,
        "instrument": INSTRUMENT,
        "side": "BUY",
        "state_code": code,
        "termination": termination,
        "cumulative_filled": filled,
        "remaining": remaining,
        "avg_fill_price": price_obj(avg),
        "observed_at": {
            "occurred_at_ns": BASE_NS + 500_000_000,
            "available_at_ns": BASE_NS + 500_000_000,
            "ingested_at_ns": BASE_NS + 600_000_000,
            "decision_at_ns": BASE_NS + 700_000_000,
        },
    }


def budget(attempts: int = 0, limit: int = 3) -> dict:
    return {
        "now_ns": BASE_NS + 1_000_000_000,
        "query_attempts": attempts,
        "max_query_attempts": limit,
        "max_missing_lag_ns": LAG_NS,
    }


def map_actions(py_actions: list[str], delta: int, avg: float | None, observed_code: str | None) -> list[dict]:
    """Mechanical Python action -> Rust action mapping."""
    out: list[dict] = []
    for kind in py_actions:
        if kind == "record_fill":
            out.append({"kind": "RECORD_FILL", "qty": delta, "price": price_obj(avg)})
        elif kind in ("confirm_cancel", "expire"):
            out.append({"kind": "APPLY_OBSERVED", "state": "CANCELLED"})
        elif kind == "reject":
            out.append({"kind": "APPLY_OBSERVED", "state": "REJECTED"})
        elif kind == "mark_unknown":
            out.append({"kind": "MARK_UNKNOWN_RECOVERY"})
        else:  # pragma: no cover - the Python vocabulary is closed
            raise SystemExit(f"unmapped python action {kind}")
    # A Python `caught_up` to FILLED is a record_fill that lands on FILLED; the
    # Rust port emits the same single action, so nothing is appended here.
    if observed_code is None:
        pass
    return out


def map_row(py: dict, delta_qty: int, avg: float | None, observed_code: str | None) -> dict:
    """Declared mapping of one measured Python finding into Rust vocabulary."""
    outcome = py["outcome"]
    cause = py["cause"]
    if outcome == "in_sync":
        return {"state": "MATCHED", "cause": None, "actions": []}
    if outcome == "caught_up":
        return {
            "state": "LAGGING",
            "cause": CAUSE[cause],
            "actions": map_actions(py["actions"], delta_qty, avg, observed_code),
        }
    # diverged: the Rust state depends on the cause, and the halt that the
    # Python reconciler carried in its own blocked set becomes explicit
    # FREEZE / ESCALATE actions.
    actions = map_actions(py["actions"], delta_qty, avg, observed_code)
    actions.append({"kind": "FREEZE"})
    actions.append({"kind": "ESCALATE"})
    return {"state": DIVERGED_STATE[cause], "cause": CAUSE[cause], "actions": actions}


CLASSIFY_ROWS: list[dict] = []


def row(
    rid: str,
    note: str,
    *,
    local_state: OrderState | None,
    broker_status: BrokerOrderStatus | None,
    order_qty: int = 100,
    cum: int = 0,
    filled: int = 0,
    avg: float | None = 100.50,
    local_avg: float | None = None,
    attempts: int = 0,
    rust_override: dict | None = None,
    delta: str | None = None,
) -> None:
    local = None if local_state is None else local_record(local_state, order_qty, cum, local_avg)
    broker = None if broker_status is None else broker_view(broker_status, filled, avg)
    finding = classify(local, broker)
    py = finding.to_dict()
    observed_code = None if broker_status is None else BROKER_STATUS[broker_status][0]
    fill_delta = max(filled - cum, 0)
    rust = rust_override if rust_override is not None else map_row(py, fill_delta, avg, observed_code)
    CLASSIFY_ROWS.append(
        {
            "id": rid,
            "note": note,
            "input": {
                "expected": rust_expected(local_state, order_qty, cum),
                "observed": rust_observed(broker_status, order_qty, filled, avg),
                "budget": budget(attempts),
            },
            "python": py,
            "rust": rust,
            "delta": delta,
        }
    )


def build_classify_rows() -> None:
    S = OrderState
    B = BrokerOrderStatus

    row(
        "c01",
        "submitted, broker acknowledges, nothing filled",
        local_state=S.PENDING_SUBMIT,
        broker_status=B.LIVE,
        rust_override={
            "state": "LAGGING",
            "cause": "BROKER_AHEAD_STATE",
            "actions": [{"kind": "APPLY_OBSERVED", "state": "ACK"}],
        },
        delta="Python leaves the ack to the OSM and reports IN_SYNC; the Rust port records "
        "SUBMITTED -> ACK, which is a state-only catch-up and emits no broker call",
    )
    row("c02", "both acknowledged, nothing filled", local_state=S.ACKNOWLEDGED, broker_status=B.LIVE)
    row(
        "c03",
        "broker is ahead by a partial fill",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.PARTIALLY_FILLED,
        filled=40,
    )
    row(
        "c04",
        "both partially filled at the same cumulative",
        local_state=S.PARTIALLY_FILLED,
        broker_status=B.PARTIALLY_FILLED,
        cum=40,
        filled=40,
        local_avg=100.5,
    )
    row(
        "c05",
        "broker is ahead by a further partial fill",
        local_state=S.PARTIALLY_FILLED,
        broker_status=B.PARTIALLY_FILLED,
        cum=40,
        filled=70,
        local_avg=100.5,
    )
    row(
        "c06",
        "lost fills: we booked more than the broker reports",
        local_state=S.PARTIALLY_FILLED,
        broker_status=B.PARTIALLY_FILLED,
        cum=70,
        filled=40,
        local_avg=100.5,
    )
    row(
        "c07",
        "broker filled the order in full",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.FILLED,
        filled=100,
    )
    row(
        "c08",
        "broker filled in full but supplied no price",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.FILLED,
        filled=100,
        avg=None,
    )
    row(
        "c09",
        "both filled",
        local_state=S.FILLED,
        broker_status=B.FILLED,
        cum=100,
        filled=100,
        local_avg=100.5,
    )
    row(
        "c10",
        "our record is terminal FILLED, the broker says cancelled",
        local_state=S.FILLED,
        broker_status=B.CANCELLED,
        cum=100,
        filled=60,
        local_avg=100.5,
    )
    row(
        "c11",
        "our record is terminal CANCELLED, the broker is still working",
        local_state=S.CANCELLED,
        broker_status=B.LIVE,
        cum=30,
        filled=30,
        local_avg=100.5,
    )
    row(
        "c12",
        "cancel in flight, broker confirms the cancel",
        local_state=S.PENDING_CANCEL,
        broker_status=B.CANCELLED,
    )
    row(
        "c13",
        "cancel in flight, broker confirms after one more fill",
        local_state=S.PENDING_CANCEL,
        broker_status=B.CANCELLED,
        cum=40,
        filled=60,
        local_avg=100.5,
    )
    row(
        "c14",
        "broker cancelled an order we never asked to cancel",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.CANCELLED,
    )
    row(
        "c15",
        "session expiry from a resting order",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.EXPIRED,
    )
    row(
        "c16",
        "session expiry after a partial fill",
        local_state=S.PARTIALLY_FILLED,
        broker_status=B.EXPIRED,
        cum=40,
        filled=40,
        local_avg=100.5,
    )
    row(
        "c17",
        "submission comes back rejected",
        local_state=S.PENDING_SUBMIT,
        broker_status=B.REJECTED,
    )
    row(
        "c18",
        "a rejection arrives for an order we believe is working",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.REJECTED,
    )
    row("c19", "both rejected", local_state=S.REJECTED, broker_status=B.REJECTED)
    row(
        "c20",
        "the broker itself reports an indeterminate state",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.UNKNOWN,
    )
    row(
        "c21",
        "recovery resolves against a still-working broker order",
        local_state=S.UNKNOWN,
        broker_status=B.PARTIALLY_FILLED,
        cum=40,
        filled=40,
        local_avg=100.5,
        rust_override={
            "state": "RECOVERING",
            "cause": "AWAITING_RESOLUTION",
            "actions": [{"kind": "RESOLVE", "observed": "PARTIAL"}],
        },
        delta="Python never auto-resolves UNKNOWN; IMP-40 §11 makes reconciliation the only exit "
        "from UNKNOWN_RECOVERY, so the port resolves to the broker-confirmed fate",
    )
    row(
        "c22",
        "recovery resolves against a cancelled broker order (restart case)",
        local_state=S.UNKNOWN,
        broker_status=B.CANCELLED,
        rust_override={
            "state": "RECOVERING",
            "cause": "AWAITING_RESOLUTION",
            "actions": [{"kind": "RESOLVE", "observed": "CANCELLED"}],
        },
        delta="same as c21",
    )
    row(
        "c23",
        "recovery resolves and books the fill the broker reports",
        local_state=S.UNKNOWN,
        broker_status=B.FILLED,
        cum=40,
        filled=100,
        local_avg=100.5,
        rust_override={
            "state": "RECOVERING",
            "cause": "AWAITING_RESOLUTION",
            "actions": [
                {"kind": "RECORD_FILL", "qty": 60, "price": price_obj(100.50)},
                {"kind": "RESOLVE", "observed": "FILLED"},
            ],
        },
        delta="same as c21, plus the outstanding fill is booked before the resolve",
    )
    row(
        "c24",
        "the broker does not list the order yet, query budget remains",
        local_state=S.ACKNOWLEDGED,
        broker_status=None,
        attempts=0,
        rust_override={
            "state": "RECOVERING",
            "cause": "MISSING_AT_BROKER",
            "actions": [{"kind": "FREEZE"}],
        },
        delta="Python has no retry budget and diverges immediately; the port queries again "
        "while the LagBudget allows it and freezes new risk meanwhile",
    )
    row(
        "c25",
        "the broker still does not list the order, budget exhausted",
        local_state=S.ACKNOWLEDGED,
        broker_status=None,
        attempts=3,
    )
    row(
        "c26",
        "no broker record for a terminal order (benign)",
        local_state=S.FILLED,
        broker_status=None,
        cum=100,
        local_avg=100.5,
    )
    row(
        "c27",
        "no broker record for an order we never submitted (benign)",
        local_state=S.CREATED,
        broker_status=None,
    )
    row(
        "c28",
        "we never submitted it but the broker is working it",
        local_state=S.CREATED,
        broker_status=B.LIVE,
        rust_override={
            "state": "DIVERGED_KNOWN",
            "cause": "STATUS_CONTRADICTION",
            "actions": [{"kind": "FREEZE"}, {"kind": "ESCALATE"}],
        },
        delta="INTENT has no edge to UNKNOWN_RECOVERY in the V3 transition table (nothing was "
        "submitted), so the port cannot mark it unknown and only freezes + escalates",
    )
    row(
        "c29",
        "the broker reports an order we do not track",
        local_state=None,
        broker_status=B.LIVE,
        rust_override={
            "state": "DIVERGED_KNOWN",
            "cause": "ORPHAN_AT_BROKER",
            "actions": [{"kind": "FREEZE"}, {"kind": "AWAIT_HUMAN_ATTRIBUTION"}],
        },
        delta="IMP-40 §18: an orphan may only be attributed by an explicit HumanCommand; the "
        "Python reconciler had no action for that and carried the halt in its blocked set",
    )
    row(
        "c30",
        "the broker filled more than the order size",
        local_state=S.ACKNOWLEDGED,
        broker_status=B.FILLED,
        filled=120,
    )
    row(
        "c31",
        "cancel in flight and one more fill arrives while it is",
        local_state=S.PENDING_CANCEL,
        broker_status=B.PARTIALLY_FILLED,
        cum=40,
        filled=70,
        local_avg=100.5,
    )
    row(
        "c32",
        "submission is partially filled before the ack is recorded",
        local_state=S.PENDING_SUBMIT,
        broker_status=B.PARTIALLY_FILLED,
        filled=30,
    )
    row(
        "c33",
        "a rejection that also reports fills",
        local_state=S.PENDING_SUBMIT,
        broker_status=B.REJECTED,
        filled=30,
        rust_override={
            "state": "DIVERGED_UNKNOWN",
            "cause": "FILLS_ON_REJECTED",
            "actions": [
                {"kind": "MARK_UNKNOWN_RECOVERY"},
                {"kind": "FREEZE"},
                {"kind": "ESCALATE"},
            ],
        },
        delta="the Python REJECTED branch applies the rejection and silently drops the reported "
        "fills; dropping booked inventory is not a catch-up, so the port halts",
    )
    row(
        "c35",
        "our record is sealed FILLED, the broker says it was cancelled at the same quantity",
        local_state=S.FILLED,
        broker_status=B.CANCELLED,
        order_qty=60,
        cum=60,
        filled=60,
        local_avg=100.5,
    )
    row(
        "c36",
        "our record is sealed CANCELLED, the broker says it filled",
        local_state=S.CANCELLED,
        broker_status=B.FILLED,
        filled=100,
    )
    row(
        "c34",
        "cancel in flight, the broker expired it instead",
        local_state=S.PENDING_CANCEL,
        broker_status=B.EXPIRED,
        cum=20,
        filled=20,
        local_avg=100.5,
    )


# ── holdings ────────────────────────────────────────────────────────────────

HOLDING_ROWS: list[dict] = []


def holding_row(
    rid: str,
    note: str,
    broker: list[tuple[str, int]],
    local: list[tuple[str, int]],
    rust: list[dict],
    delta: str | None = None,
) -> None:
    holdings = [Holding(symbol=s, qty=q, avg_price=100.0, current_price=101.0) for s, q in broker]
    report = classify_holdings(holdings, [s for s, _ in local])
    HOLDING_ROWS.append(
        {
            "id": rid,
            "note": note,
            "input": {
                "broker": [{"instrument": s, "qty": q} for s, q in broker],
                "local_lots": [{"instrument": s, "qty": q} for s, q in local],
            },
            "python": report.to_dict(),
            "rust": rust,
            "delta": delta,
        }
    )


def owned(sym: str, qty: int) -> dict:
    return {
        "instrument": sym,
        "broker_qty": qty,
        "local_qty": qty,
        "status": "BOT_OWNED",
        "owner_present": True,
        "actions": [],
    }


def external(sym: str, qty: int) -> dict:
    return {
        "instrument": sym,
        "broker_qty": qty,
        "local_qty": 0,
        "status": "EXTERNAL",
        "owner_present": False,
        "actions": [{"kind": "FREEZE"}, {"kind": "AWAIT_HUMAN_ATTRIBUTION"}],
    }


def unreconciled(sym: str, broker_qty: int, local_qty: int) -> dict:
    return {
        "instrument": sym,
        "broker_qty": broker_qty,
        "local_qty": local_qty,
        "status": "UNKNOWN_RECONCILED",
        "owner_present": True,
        "actions": [{"kind": "FREEZE"}, {"kind": "PROTECT"}, {"kind": "ESCALATE"}],
    }


def build_holding_rows() -> None:
    holding_row(
        "h01",
        "one holding we opened, quantities agree",
        broker=[("005930", 100)],
        local=[("005930", 100)],
        rust=[owned("005930", 100)],
    )
    holding_row(
        "h02",
        "orphan: a holding we never opened",
        broker=[("005180", 50)],
        local=[],
        rust=[external("005180", 50)],
    )
    holding_row(
        "h03",
        "orphan beside one of ours",
        broker=[("005930", 100), ("035720", 10)],
        local=[("005930", 100)],
        rust=[owned("005930", 100), external("035720", 10)],
    )
    holding_row(
        "h04",
        "two orphans, nothing of ours",
        broker=[("000660", 7), ("051910", 1)],
        local=[],
        rust=[external("000660", 7), external("051910", 1)],
    )
    holding_row(
        "h05",
        "quantity mismatch: the broker holds less than our lot",
        broker=[("005930", 60)],
        local=[("005930", 100)],
        rust=[unreconciled("005930", 60, 100)],
        delta="Python classifies by symbol membership only and answers BOT_OWNED; STRATEGY §14 "
        "makes an unattributable quantity UNKNOWN_RECONCILED (no new entry, protective exit ok)",
    )
    holding_row(
        "h06",
        "quantity mismatch: the broker holds more than our lot",
        broker=[("005930", 140)],
        local=[("005930", 100)],
        rust=[unreconciled("005930", 140, 100)],
        delta="same as h05",
    )
    holding_row(
        "h07",
        "our lot is not in the broker balance at all",
        broker=[],
        local=[("005930", 100)],
        rust=[unreconciled("005930", 0, 100)],
        delta="the Python classifier only walks broker rows, so this lot is invisible to it; the "
        "port classifies it as UNKNOWN_RECONCILED instead of leaving it unclassified",
    )
    holding_row(
        "h08",
        "one matching lot beside one mismatched lot",
        broker=[("005930", 100), ("068270", 20)],
        local=[("005930", 100), ("068270", 19)],
        rust=[owned("005930", 100), unreconciled("068270", 20, 19)],
        delta="same as h05 for 068270",
    )


def main() -> None:
    build_classify_rows()
    build_holding_rows()
    doc = {
        "generated_by": "scratchpad/gen_reconcile_parity.py",
        "python_source": [
            "stockbot/execution/order_reconciler.py::classify",
            "stockbot/execution/position_ownership.py::classify_holdings",
        ],
        "numeric": {"price_scale": SCALE, "qty_scale": 0},
        "vocabulary_map": {
            "local_state": {k.value: v for k, v in LOCAL_STATE.items()},
            "local_state_unmapped": {k.value: v for k, v in LOCAL_STATE_UNMAPPED.items()},
            "broker_status": {
                k.value: {"state_code": v[0], "termination": v[1]}
                for k, v in BROKER_STATUS.items()
            },
            "cause": CAUSE,
            "outcome": {
                "in_sync": "MATCHED",
                "caught_up": "LAGGING",
                "diverged": DIVERGED_STATE,
            },
            "action": {
                "record_fill": "RECORD_FILL",
                "confirm_cancel": "APPLY_OBSERVED{CANCELLED}",
                "expire": "APPLY_OBSERVED{CANCELLED}",
                "reject": "APPLY_OBSERVED{REJECTED}",
                "mark_unknown": "MARK_UNKNOWN_RECOVERY",
                "(reconciler blocked set)": "FREEZE + ESCALATE",
            },
            "ownership": {"bot_owned": "BOT_OWNED", "external": "EXTERNAL"},
        },
        "classify": CLASSIFY_ROWS,
        "holdings": HOLDING_ROWS,
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    deltas = sum(1 for r in CLASSIFY_ROWS + HOLDING_ROWS if r["delta"])
    print(f"wrote {OUT}")
    print(f"classify rows: {len(CLASSIFY_ROWS)}  holdings rows: {len(HOLDING_ROWS)}  deltas: {deltas}")


if __name__ == "__main__":
    main()
