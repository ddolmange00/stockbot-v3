#!/usr/bin/env python3
"""Regenerates ``python_parity.json`` — the Python producer's own answers for the
inputs ``tests/parity.rs`` feeds the Rust port.

    <venv>/python rust/stock-broker-view/tests/fixtures/make_python_parity.py

Run from anywhere; it imports the repository's ``stockbot`` package and writes
only below a temporary directory and this fixture file. Every expected value
below comes from the Python functions the Toss poller and its consumer call
(``TossPositionSync.run``, ``write_daily_pnl_sample``, ``build_capital_snapshot``,
``detect_capital_flow``, ``record_capital_flow``, ``parse_toss_order``), never
from a hand-written literal.
"""
from __future__ import annotations

import json
import sys
import tempfile
from decimal import Decimal
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO))

from stockbot.integrations.toss.sync_positions import TossPositionSync  # noqa: E402
from stockbot.portfolio.toss_account_ledger import (  # noqa: E402
    build_capital_snapshot,
    detect_capital_flow,
    load_capital_flows,
    parse_toss_order,
    record_capital_flow,
    write_daily_pnl_sample,
)
from stockbot.shared.contracts.external_broker_snapshot import (  # noqa: E402
    ExternalBrokerSnapshot,
    TossAccount,
    TossHoldingsOverview,
)
from stockbot.shared.paths import capital_flow_log_path  # noqa: E402
from stockbot.shared.utils.atomic_json import read_json  # noqa: E402

OUT = Path(__file__).resolve().parent / "python_parity.json"
SALT = b"parity-salt-0123456789abcdef"

ACCOUNTS = {"result": [
    {"accountNo": "12345678901", "accountSeq": 1, "accountType": "BROKERAGE"},
    {"accountNo": "98765432109", "accountSeq": 2, "accountType": "FUTURE_TYPE"},
]}


def item(symbol, name, country, currency, qty, last, avg, purchase, amount, after,
         pl, pl_after, rate, rate_after, daily, daily_rate, commission, tax):
    return {
        "symbol": symbol, "name": name, "marketCountry": country, "currency": currency,
        "quantity": qty, "lastPrice": last, "averagePurchasePrice": avg,
        "marketValue": {"purchaseAmount": purchase, "amount": amount, "amountAfterCost": after},
        "profitLoss": {"amount": pl, "amountAfterCost": pl_after, "rate": rate,
                       "rateAfterCost": rate_after},
        "dailyProfitLoss": {"amount": daily, "rate": daily_rate},
        "cost": {"commission": commission, "tax": tax},
    }


def holdings(items, market_krw):
    return {"result": {
        "totalPurchaseAmount": {"krw": "1841000.00", "usd": None},
        "marketValue": {"amount": {"krw": market_krw, "usd": "862.20"},
                        "amountAfterCost": {"krw": "1881500", "usd": None}},
        "profitLoss": {"amount": {"krw": "41000", "usd": None},
                       "amountAfterCost": {"krw": "40500", "usd": None},
                       "rate": "0.0222", "rateAfterCost": "0.0220"},
        "dailyProfitLoss": {"amount": {"krw": "5900", "usd": None}, "rate": "0.0031"},
        "items": items,
    }}


SAMSUNG = item("005930", "삼성전자", "KR", "KRW", "5", "75500", "72000.00", "360000", "377500.00",
               "377200", "17500", "17200", "0.0486", "0.0478", "2500", "0.0067", "300", None)
HYNIX = item("000660", "SK하이닉스", "KR", "KRW", "2", "148000", "150000", "300000", "296000",
             "295800", "-4000", "-4200", "-0.0133", "-0.014", "-1000", "-0.0034", "200", None)
APPLE = item("AAPL", "Apple", "US", "USD", "0.12345678901234567890123456789", "215.55",
             "210.10", "840.40", "862.20", "862.10", "21.80", "21.70", "0.0259", "0.0258",
             "3.20", "0.0037", "0.10", "0.02")
SAMSUNG_MORE = dict(SAMSUNG, quantity="8", averagePurchasePrice="72500.5",
                    marketValue={"purchaseAmount": "580004", "amount": "604000",
                                 "amountAfterCost": "603500"})

SYNCS = [
    {"observed_at": "2026-09-24T07:00:00.123456+00:00",
     "holdings": holdings([SAMSUNG, HYNIX, APPLE], "1882000"),
     "buying_power": {"KRW": "1500000.00", "USD": "250.75"}},
    {"observed_at": "2026-09-25T05:58:30+00:00",
     "holdings": holdings([APPLE, SAMSUNG_MORE], "1605000"),
     "buying_power": {"KRW": "1700000", "USD": "250.75"}},
]


class Client:
    def __init__(self, sync):
        self.sync = sync

    def accounts(self):
        return TossAccount.parse_many(ACCOUNTS)

    def holdings(self, account_seq):
        return TossHoldingsOverview.from_api_response(self.sync["holdings"])

    def buying_power(self, account_seq, currency):
        return self.sync["buying_power"][currency]


def decimals():
    texts = ["377500.00", "007.50", "0.00", "-0", "1E+2", "1e2", "100", "0.0000001",
             "0.000001", "123.456e-10", ".5", "5.", "+3", " 12 ", "0E+2",
             "0.12345678901234567890123456789", "72000.000000000000000000000001"]
    ops = [("add", "0", "377500.00"), ("add", "1500000", "377500.00"),
           ("mul", "250.75", "1387.84"), ("sub", "1500000", "1500000"), ("add", "-1", "-0"),
           ("add", "-0", "-0"), ("add", "-0", "0"), ("sub", "0.00", "0.00"),
           ("add", "1E+2", "1"), ("mul", "1E+2", "3"),
           ("add", "0.12345678901234567890123456789", "0"),
           ("add", "9999999999999999999999999999.5", "0"),
           ("mul", "72000.000000000000000000000001", "2"),
           ("sub", "200000.00", "-50015"), ("mul", "250.75", "1390.0")]
    out = {"str": {t: str(Decimal(t)) for t in texts}, "ops": []}
    for op, a, b in ops:
        x, y = Decimal(a), Decimal(b)
        value = {"add": x + y, "sub": x - y, "mul": x * y}[op]
        out["ops"].append([op, a, b, str(value)])
    return out


def main() -> None:
    fixture = {"salt": SALT.decode(), "accounts": ACCOUNTS, "syncs": [], "decimals": decimals()}
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        snapshot_path = root / "state" / "external_broker_snapshot.json"
        receipts = root / "ledger" / "events"
        snapshots = []
        for sync in SYNCS:
            result = TossPositionSync(
                client=Client(sync), account_seq=1, local_salt=SALT,
                snapshot_path=snapshot_path, receipts_dir=receipts,
            ).run(observed_at=sync["observed_at"])
            snapshot = read_json(snapshot_path)
            snapshots.append(snapshot)
            learning = root / "learning"
            sample = read_json(write_daily_pnl_sample(
                ExternalBrokerSnapshot.from_dict(snapshot), learning_dir=learning,
                observed_at=snapshot["observed_at"]))
            fixture["syncs"].append({
                **sync,
                "expected_snapshot": snapshot,
                "expected_receipt": result.receipt.to_dict(),
                "expected_pnl_sample": sample,
            })

        # Capital snapshots.
        first, second = (ExternalBrokerSnapshot.from_dict(s) for s in snapshots)
        usd_none = dict(snapshots[1], cash={"krw": "1700000", "usd": None})
        usd_zero = dict(snapshots[1], cash={"krw": "1700000", "usd": "0.00"})
        cases = [
            ("fresh_fx", snapshots[0], 1387.84, "2026-09-24T06:59:00+00:00"),
            ("stale_fx", snapshots[0], 1390.0, "2026-09-23T20:00:00+00:00"),
            ("no_fx", snapshots[1], None, None),
            ("usd_unknown", usd_none, None, None),
            ("usd_zero", usd_zero, None, None),
        ]
        fixture["capital"] = []
        for name, doc, rate, as_of in cases:
            snap = ExternalBrokerSnapshot.from_dict(doc)
            fixture["capital"].append({
                "name": name, "snapshot": doc, "rate": rate, "as_of": as_of,
                "expected": build_capital_snapshot(
                    snap, observed_at=snap.observed_at,
                    usdkrw=None if rate is None else Decimal(str(rate)), usdkrw_as_of=as_of),
            })
        del first, second

        # Capital flows.
        prev = build_capital_snapshot(ExternalBrokerSnapshot.from_dict(snapshots[0]),
                                      observed_at=snapshots[0]["observed_at"])
        curr = build_capital_snapshot(ExternalBrokerSnapshot.from_dict(snapshots[1]),
                                      observed_at=snapshots[1]["observed_at"])
        orders = [
            {"order_id": "b1", "currency": "KRW", "side": "BUY", "filled_amount": "50000",
             "commission": "15", "tax": "0", "settlement_date": "2026-09-25",
             "filled_at": "2026-09-23T10:00:00+09:00"},
            {"order_id": "u1", "currency": "USD", "side": "SELL", "filled_amount": "100",
             "settlement_date": "2026-09-25"},
            {"order_id": "old", "currency": "KRW", "side": "SELL", "filled_amount": "9",
             "filled_at": "2026-08-01T10:00:00+09:00"},
        ]
        missing = orders + [{"order_id": "m", "currency": "KRW", "side": "SELL",
                             "filled_amount": "10", "filled_at": "2026-09-24T10:00:00+09:00"}]
        jpy = orders + [{"order_id": "j", "currency": "JPY", "side": "SELL",
                         "filled_amount": "10", "settlement_date": "2026-09-25"}]
        small = dict(curr, components=dict(curr["components"], cash_krw="1450010"))
        fx_moved = dict(curr, components=dict(curr["components"], cash_usd="100"))
        flows = [
            ("deposit", prev, curr, orders), ("missing_settlement", prev, curr, missing),
            ("unsupported", prev, curr, jpy), ("below", prev, small, orders),
            ("fx_moved", prev, fx_moved, orders), ("no_previous", None, curr, orders),
            ("same_day", curr, curr, orders),
        ]
        fixture["flows"] = []
        for name, p, c, o in flows:
            event, reason = detect_capital_flow(p, c, orders=o)
            fixture["flows"].append({"name": name, "previous": p, "current": c, "orders": o,
                                     "expected_event": event, "expected_reason": reason})

        # Flow ledger revisions.
        event, _ = detect_capital_flow(prev, curr, orders=orders)
        learning = root / "flows"
        revised = dict(event, amount_krw="300015.00")
        recorded = [record_capital_flow(e, learning_dir=learning)
                    for e in (event, event, revised, revised)]
        rows = []
        base = capital_flow_log_path(learning)
        for path in sorted(base.parent.glob("capital_flows*.jsonl")):
            for line in path.read_text(encoding="utf-8").splitlines():
                row = json.loads(line)
                row.pop("at_utc", None)
                rows.append(row)
        fixture["flow_ledger"] = {"events": [event, event, revised, revised],
                                  "recorded": recorded, "rows": rows,
                                  "latest": [r | {} for r in load_capital_flows(learning)]}
        for row in fixture["flow_ledger"]["latest"]:
            row.pop("at_utc", None)

        # Orders.
        raw_orders = [
            {"orderId": "ord-1", "symbol": "005930", "side": "BUY", "orderType": "LIMIT",
             "timeInForce": "DAY", "status": "FILLED", "price": "70000", "quantity": "10",
             "currency": "KRW", "orderedAt": "2026-09-21T10:00:00+09:00", "canceledAt": None,
             "execution": {"filledQuantity": "10", "averageFilledPrice": "70000",
                           "filledAmount": "700000", "commission": "100", "tax": "0",
                           "filledAt": "2026-09-21T10:00:01+09:00",
                           "settlementDate": "2026-09-23"}},
            {"orderId": "ord-2", "symbol": "AAPL", "side": "SELL", "status": "OPEN",
             "execution": None},
            {"orderId": "", "symbol": "X"},
            {"symbol": "X"},
        ]
        fixture["orders"] = [{"raw": r, "expected": parse_toss_order(r)} for r in raw_orders]

    OUT.write_text(json.dumps(fixture, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
