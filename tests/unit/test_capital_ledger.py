"""STR-1 — 실계좌 자본(NAV) 스냅샷 · 입금 사건 원장 · 명목자본 괴리 뷰.

주문 경로 무접촉(토스 GET 산출물 판독만) · 네트워크 0(스냅샷 객체를 직접 만든다).
"""
from __future__ import annotations

from decimal import Decimal

import pytest

from stockbot.portfolio.toss_account_ledger import (
    CAPITAL_DEPOSIT,
    CAPITAL_WITHDRAWAL,
    build_capital_snapshot,
    build_capital_view,
    detect_capital_flow,
    load_capital_flows,
    load_capital_snapshots,
    record_capital_flow,
    settled_cash_flow_krw,
    write_capital_snapshot,
)
from stockbot.shared.contracts.external_broker_snapshot import (
    ExternalBrokerCash,
    ExternalBrokerSnapshot,
    ExternalBrokerTotals,
)


def _snapshot(*, krw="1000000", usd="0", market="2500000", observed_at="2026-09-14T07:00:00+00:00"):
    return ExternalBrokerSnapshot(
        schema_version="external_broker_snapshot.v1",
        snapshot_id="snap",
        broker="TOSS",
        account_id="toss_acct_x",
        observed_at=observed_at,
        status="LIVE",
        positions=(),
        cash=ExternalBrokerCash(
            krw=Decimal(krw), usd=None if usd is None else Decimal(usd)
        ),
        totals=ExternalBrokerTotals(
            purchase_krw=Decimal("2400000"), market_krw=Decimal(market),
            pnl_krw=Decimal("100000"), pnl_rate=Decimal("0.04"),
            daily_pnl_krw=Decimal("1000"), daily_pnl_rate=Decimal("0.001"),
        ),
    )


def test_nav_is_cash_plus_holdings_in_krw() -> None:
    body = build_capital_snapshot(_snapshot(), observed_at="2026-09-14T07:00:00+00:00")
    assert body["status"] == "OK"
    assert body["nav_krw"] == "3500000"
    assert body["components"]["cash_usd_krw"] == "0"
    assert body["kst_date"] == "2026-09-14"


def test_usd_cash_is_converted_with_a_fresh_rate() -> None:
    body = build_capital_snapshot(
        _snapshot(usd="100"),
        observed_at="2026-09-14T07:00:00+00:00",
        usdkrw=Decimal("1400"),
        usdkrw_as_of="2026-09-14T06:30:00+00:00",
    )
    assert body["status"] == "OK"
    assert body["nav_krw"] == "3640000"        # 1,000,000 + 140,000 + 2,500,000
    assert body["fx"]["status"] == "OK"


def test_stale_or_missing_fx_refuses_to_make_a_nav() -> None:
    """환율이 6시간을 넘으면 NAV 를 만들지 않는다(옛 환율로 자본을 날조하지 않는다)."""
    stale = build_capital_snapshot(
        _snapshot(usd="100"),
        observed_at="2026-09-14T07:00:00+00:00",
        usdkrw=Decimal("1400"),
        usdkrw_as_of="2026-09-13T07:00:00+00:00",
    )
    assert stale["status"] == "FX_UNUSABLE"
    assert stale["nav_krw"] is None
    assert stale["fx"]["status"] == "STALE"

    missing = build_capital_snapshot(_snapshot(usd="100"), observed_at="2026-09-14T07:00:00+00:00")
    assert missing["status"] == "FX_UNUSABLE"
    assert missing["nav_krw"] is None


def test_unknown_usd_cash_is_not_downgraded_to_zero() -> None:
    body = build_capital_snapshot(_snapshot(usd=None), observed_at="2026-09-14T07:00:00+00:00")
    assert body["status"] == "USD_CASH_UNKNOWN"
    assert body["nav_krw"] is None
    assert body["components"]["cash_usd"] is None


def test_daily_snapshot_is_one_file_per_kst_day(tmp_path) -> None:
    write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T01:00:00+00:00",
    )
    dest, payload = write_capital_snapshot(
        _snapshot(krw="1200000"), learning_dir=tmp_path, observed_at="2026-09-14T06:00:00+00:00",
    )
    assert dest.name == "2026-09-14.json"
    assert payload["components"]["cash_krw"] == "1200000"
    assert [row["kst_date"] for row in load_capital_snapshots(tmp_path)] == ["2026-09-14"]


def _order(**kw):
    row = {
        "order_id": "o1", "symbol": "005930", "side": "BUY", "currency": "KRW",
        "filled_amount": "500000", "commission": "75", "tax": "0",
        "settlement_date": "2026-09-15", "status": "FILLED",
    }
    row.update(kw)
    return row


def test_settlement_window_is_exclusive_on_the_left() -> None:
    orders = [_order(settlement_date="2026-09-14"), _order(order_id="o2", side="SELL")]
    amount, basis = settled_cash_flow_krw(orders, after="2026-09-14", through="2026-09-15")
    assert basis == "settlement_date"
    assert amount == Decimal("499925")          # 매도 1건만 구간 안(500000 - 75)


def test_a_deposit_is_the_cash_delta_minus_settled_trades(tmp_path) -> None:
    _, previous = write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    _, current = write_capital_snapshot(
        _snapshot(krw="1499925"), learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
    )
    # 매수 정산 500,075 원이 빠졌는데 예수금이 499,925 늘었다 → 순입금 1,000,000.
    flow, reason = detect_capital_flow(previous, current, orders=[_order()])
    assert flow["kind"] == CAPITAL_DEPOSIT
    assert flow["amount_krw"] == "1000000"
    assert flow["attribution_basis"] == "settlement_date"
    assert reason == "settlement_date"

    assert record_capital_flow(flow, learning_dir=tmp_path) is True
    assert record_capital_flow(flow, learning_dir=tmp_path) is False      # 멱등(같은 금액)
    rows = load_capital_flows(tmp_path)
    assert len(rows) == 1 and rows[0]["flow_key"] == "2026-09-14->2026-09-15"


def test_a_second_deposit_on_the_same_day_corrects_the_recorded_amount(tmp_path) -> None:
    """같은 날짜쌍의 금액이 커지면 보정 행으로 갱신한다(1차 입금 금액에 멈추지 않는다)."""
    _, previous = write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    _, first = write_capital_snapshot(
        _snapshot(krw="2000000"), learning_dir=tmp_path, observed_at="2026-09-15T02:00:00+00:00",
    )
    flow_1, _ = detect_capital_flow(previous, first, orders=[])
    assert record_capital_flow(flow_1, learning_dir=tmp_path) is True

    # 같은 날 오후 2차 입금 500,000 → 같은 날짜쌍의 순입금이 1,500,000 으로 커진다.
    _, second = write_capital_snapshot(
        _snapshot(krw="2500000"), learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
    )
    flow_2, _ = detect_capital_flow(previous, second, orders=[])
    assert flow_2["amount_krw"] == "1500000"
    assert record_capital_flow(flow_2, learning_dir=tmp_path) is True

    rows = load_capital_flows(tmp_path)
    assert len(rows) == 1                        # 날짜쌍당 1건(최신 revision)
    assert rows[0]["amount_krw"] == "1500000"
    assert rows[0]["revision"] == 2 and rows[0]["supersedes_revision"] == 1
    view = build_capital_view(
        learning_dir=tmp_path, nominal_equity_krw=None, nominal_source="x",
    )
    assert view["deposit_total_krw"] == "1500000"     # 두 번 세지 않는다


def test_a_withdrawal_is_the_same_event_with_the_other_sign(tmp_path) -> None:
    _, previous = write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    _, current = write_capital_snapshot(
        _snapshot(krw="700000"), learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
    )
    flow, _ = detect_capital_flow(previous, current, orders=[])
    assert flow["kind"] == CAPITAL_WITHDRAWAL
    assert flow["amount_krw"] == "-300000"


def test_currency_conversion_is_not_read_as_a_withdrawal(tmp_path) -> None:
    """원화 -100만 / 달러 +700 = 환전이다. 출금으로 적으면 자본곡선이 없는 유출을 뺀다."""
    _, previous = write_capital_snapshot(
        _snapshot(krw="2000000", usd="0"),
        learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
        usdkrw=Decimal("1400"), usdkrw_as_of="2026-09-14T06:30:00+00:00",
    )
    _, current = write_capital_snapshot(
        _snapshot(krw="1000000", usd="700"),
        learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
        usdkrw=Decimal("1400"), usdkrw_as_of="2026-09-15T06:30:00+00:00",
    )
    flow, reason = detect_capital_flow(previous, current, orders=[])
    assert flow is None
    assert reason == "fx_conversion_unresolved"


def test_trade_settlement_alone_is_not_a_deposit(tmp_path) -> None:
    _, previous = write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    _, current = write_capital_snapshot(
        _snapshot(krw="1499925"), learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
    )
    sell = _order(side="SELL", filled_amount="500000", commission="75")
    flow, reason = detect_capital_flow(previous, current, orders=[sell])
    assert flow is None and reason == "below_threshold"


def test_missing_settlement_date_refuses_to_judge(tmp_path) -> None:
    """결제일을 모르면 입금 사건을 만들지 않는다(체결일로 추정하지 않는다)."""
    _, previous = write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    _, current = write_capital_snapshot(
        _snapshot(krw="2000000"), learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
    )
    blind = _order(settlement_date=None, filled_at="2026-09-14T01:00:00+00:00")
    flow, reason = detect_capital_flow(previous, current, orders=[blind])
    assert flow is None and reason == "missing_settlement_date"
    amount, basis = settled_cash_flow_krw([blind], after="2026-09-14", through="2026-09-15")
    assert (amount, basis) == (None, "missing_settlement_date")


def test_a_missing_settlement_date_outside_the_window_does_not_block_detection(tmp_path) -> None:
    """창 밖(몇 달 전) 결제일 결측 1건이 입금 탐지를 영구히 막지 않는다."""
    _, previous = write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    _, current = write_capital_snapshot(
        _snapshot(krw="2000000"), learning_dir=tmp_path, observed_at="2026-09-15T07:00:00+00:00",
    )
    stale_blind = _order(
        order_id="old", settlement_date=None, filled_at="2026-05-02T01:00:00+00:00",
    )
    amount, basis = settled_cash_flow_krw(
        [stale_blind], after="2026-09-14", through="2026-09-15",
    )
    assert (amount, basis) == (Decimal("0"), "settlement_date")
    flow, reason = detect_capital_flow(previous, current, orders=[stale_blind])
    assert reason == "settlement_date"
    assert flow["kind"] == CAPITAL_DEPOSIT and flow["amount_krw"] == "1000000"


def test_capital_view_reports_the_gap_against_nominal_equity(tmp_path) -> None:
    write_capital_snapshot(
        _snapshot(krw="1000000"), learning_dir=tmp_path, observed_at="2026-09-14T07:00:00+00:00",
    )
    view = build_capital_view(
        learning_dir=tmp_path,
        nominal_equity_krw=20_000_000.0,
        nominal_source="equity_curve.equity_base_krw",
    )
    assert view["status"] == "OK"
    assert view["gap_krw"] == "-16500000.00"
    assert view["gap_pct"] == pytest.approx(-82.5)


def test_capital_view_is_honest_when_nothing_has_been_sampled(tmp_path) -> None:
    view = build_capital_view(
        learning_dir=tmp_path, nominal_equity_krw=20_000_000.0, nominal_source="x",
    )
    assert view["status"] == "OFFLINE"
    assert "폴러" in view["blank_reason"]
    assert view["gap_krw"] is None
