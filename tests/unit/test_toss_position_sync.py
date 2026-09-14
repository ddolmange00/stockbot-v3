"""Durable, redacted Toss manual-position snapshot tests."""
from __future__ import annotations

import json
from decimal import Decimal
from pathlib import Path

import pytest

from stockbot.integrations.toss.sync_positions import (
    TossPositionSync,
    pseudonymous_account_id,
)
from stockbot.shared.contracts.external_broker_snapshot import (
    CurrencyAmounts,
    DailyProfitLoss,
    HoldingCost,
    MarketValue,
    OverviewDailyProfitLoss,
    OverviewMarketValue,
    OverviewProfitLoss,
    ProfitLoss,
    TossAccount,
    TossHolding,
    TossHoldingsOverview,
)
from stockbot.shared.utils.atomic_json import read_json


def _holding(
    symbol: str,
    *,
    quantity: str = "10",
    average: str = "65000.10",
) -> TossHolding:
    return TossHolding(
        symbol=symbol,
        name=f"name-{symbol}",
        market_country="KR",
        currency="KRW",
        quantity=Decimal(quantity),
        last_price=Decimal("72000.20"),
        average_purchase_price=Decimal(average),
        market_value=MarketValue(
            purchase_amount=Decimal("650001"),
            amount=Decimal("720002"),
            amount_after_cost=Decimal("719900.3"),
        ),
        profit_loss=ProfitLoss(
            amount=Decimal("70001"),
            amount_after_cost=Decimal("69899.3"),
            rate=Decimal("0.1077"),
            rate_after_cost=Decimal("0.1075"),
        ),
        daily_profit_loss=DailyProfitLoss(
            amount=Decimal("1000.01"), rate=Decimal("0.0141")
        ),
        cost=HoldingCost(commission=Decimal("101.7"), tax=None),
    )


def _overview(*items: TossHolding) -> TossHoldingsOverview:
    zero = CurrencyAmounts(krw=Decimal("0"), usd=None)
    return TossHoldingsOverview(
        total_purchase_amount=zero,
        market_value=OverviewMarketValue(amount=zero, amount_after_cost=zero),
        profit_loss=OverviewProfitLoss(
            amount=zero,
            amount_after_cost=zero,
            rate=Decimal("0"),
            rate_after_cost=Decimal("0"),
        ),
        daily_profit_loss=OverviewDailyProfitLoss(amount=zero, rate=Decimal("0")),
        items=items,
    )


class _Client:
    def __init__(self, books: list[TossHoldingsOverview]) -> None:
        self._books = iter(books)
        self.accounts_calls = 0
        self.holdings_calls: list[int] = []

    def accounts(self) -> tuple[TossAccount, ...]:
        self.accounts_calls += 1
        return (TossAccount("12345678901", 7, "BROKERAGE"),)

    def holdings(self, account_seq: int) -> TossHoldingsOverview:
        self.holdings_calls.append(account_seq)
        return next(self._books)


def test_pseudonym_is_keyed_stable_and_does_not_reveal_account_number() -> None:
    first = pseudonymous_account_id("12345678901", b"a-local-salt-value")
    second = pseudonymous_account_id("12345678901", b"a-local-salt-value")
    other_salt = pseudonymous_account_id("12345678901", b"another-local-salt")

    assert first == second
    assert first.startswith("toss_acct_")
    assert first != other_salt
    assert "12345678901" not in first


def test_sync_writes_atomic_redacted_advisory_snapshot_and_new_receipt(tmp_path) -> None:
    client = _Client([_overview(_holding("005930"))])
    snapshot_path = tmp_path / "external_broker_snapshot.json"
    receipts_dir = tmp_path / "receipts"
    sync = TossPositionSync(
        client=client,
        account_seq=7,
        local_salt=b"a-local-salt-value",
        snapshot_path=snapshot_path,
        receipts_dir=receipts_dir,
    )

    result = sync.run(observed_at="2026-07-30T09:20:58+09:00")
    stored = read_json(snapshot_path)
    encoded = json.dumps(stored, ensure_ascii=False)

    assert result.snapshot.schema_version == "external_broker_snapshot.v1"
    assert result.snapshot.status == "LIVE"
    assert client.accounts_calls == 1
    assert client.holdings_calls == [7]
    assert "12345678901" not in encoded
    assert "accountNo" not in encoded and "account_seq" not in encoded
    assert stored["positions"][0]["ownership"] == "MANUAL_EXTERNAL"
    assert stored["positions"][0]["execution_authority"] == "ADVISORY_ONLY"
    assert stored["positions"][0]["quantity"] == "10"
    assert stored["positions"][0]["actual_avg_entry"] == "65000.10"
    assert [event.event_type for event in result.receipt.events] == ["NEW"]
    assert len(list(receipts_dir.glob("*.json"))) == 1


def test_diff_is_restart_safe_and_emits_all_position_changes(tmp_path) -> None:
    initial = _overview(
        _holding("A", quantity="10", average="100"),
        _holding("B", quantity="10", average="100"),
        _holding("C", quantity="10", average="100"),
        _holding("D", quantity="10", average="100"),
    )
    changed = _overview(
        _holding("A", quantity="12", average="100"),
        _holding("B", quantity="8", average="100"),
        _holding("C", quantity="10", average="101"),
        _holding("E", quantity="1", average="50"),
    )
    client = _Client([initial, changed, changed])
    sync = TossPositionSync(
        client=client,
        account_seq=7,
        local_salt=b"a-local-salt-value",
        snapshot_path=tmp_path / "snapshot.json",
        receipts_dir=tmp_path / "receipts",
    )
    sync.run(observed_at="2026-07-30T09:20:00+09:00")
    result = sync.run(observed_at="2026-07-30T09:21:00+09:00")
    restarted = TossPositionSync(
        client=client,
        account_seq=7,
        local_salt=b"a-local-salt-value",
        snapshot_path=tmp_path / "snapshot.json",
        receipts_dir=tmp_path / "receipts",
    ).run(observed_at="2026-07-30T09:22:00+09:00")

    assert {(event.symbol, event.event_type) for event in result.receipt.events} == {
        ("A", "INCREASED"),
        ("B", "REDUCED"),
        ("C", "AVG_PRICE_CHANGED"),
        ("D", "CLOSED"),
        ("E", "NEW"),
    }
    assert restarted.receipt.events == ()
    event_ids = [event.event_id for event in result.receipt.events]
    assert len(event_ids) == len(set(event_ids))


def test_account_mismatch_fails_before_holdings_and_preserves_previous_snapshot(tmp_path) -> None:
    client = _Client([_overview(_holding("005930"))])
    snapshot_path = tmp_path / "snapshot.json"
    sync = TossPositionSync(
        client=client,
        account_seq=7,
        local_salt=b"a-local-salt-value",
        snapshot_path=snapshot_path,
        receipts_dir=tmp_path / "receipts",
    )
    sync.run(observed_at="2026-07-30T09:20:00+09:00")
    before = snapshot_path.read_bytes()

    mismatch = TossPositionSync(
        client=client,
        account_seq=999,
        local_salt=b"a-local-salt-value",
        snapshot_path=snapshot_path,
        receipts_dir=tmp_path / "receipts",
    )
    try:
        mismatch.run(observed_at="2026-07-30T09:21:00+09:00")
    except ValueError as exc:
        assert "configured account_seq was not returned" in str(exc)
    else:
        raise AssertionError("account mismatch must fail closed")
    assert snapshot_path.read_bytes() == before


def test_receipt_survives_crash_before_snapshot_and_restart_does_not_duplicate_event(
    tmp_path, monkeypatch
) -> None:
    import stockbot.integrations.toss.sync_positions as module

    snapshot_path = tmp_path / "snapshot.json"
    receipts_dir = tmp_path / "receipts"
    client = _Client([_overview(_holding("005930")), _overview(_holding("005930"))])
    sync = TossPositionSync(
        client=client,
        account_seq=7,
        local_salt=b"a-local-salt-value",
        snapshot_path=snapshot_path,
        receipts_dir=receipts_dir,
    )
    real_write = module.write_json
    writes = 0

    def crash_on_snapshot(path, data):
        nonlocal writes
        writes += 1
        if Path(path) == snapshot_path:
            raise OSError("simulated crash before snapshot replace")
        real_write(path, data)

    monkeypatch.setattr(module, "write_json", crash_on_snapshot)
    with pytest.raises(OSError, match="simulated crash"):
        sync.run(observed_at="2026-07-30T09:20:00+09:00")
    assert writes == 2
    assert not snapshot_path.exists()
    first_receipt = read_json(next(receipts_dir.glob("*.json")))
    assert [event["event_type"] for event in first_receipt["events"]] == ["NEW"]

    monkeypatch.setattr(module, "write_json", real_write)
    restarted = sync.run(observed_at="2026-07-30T09:21:00+09:00")
    assert restarted.receipt.events == ()
    assert snapshot_path.exists()
