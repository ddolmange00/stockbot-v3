from __future__ import annotations

import json
from datetime import date
from decimal import Decimal

from stockbot.portfolio.toss_account_ledger import (
    advisory_action_band,
    annotate_realized_order_pnl,
    apply_live_quotes_to_lane,
    apply_position_events,
    build_order_history_view,
    classify_entry_style,
    parse_toss_order,
    summarize_pnl_windows,
    upsert_toss_orders,
    write_daily_pnl_sample,
)
from stockbot.shared.contracts.external_broker_snapshot import (
    DailyProfitLoss,
    ExternalBrokerCash,
    ExternalBrokerSnapshot,
    ExternalBrokerTotals,
    ExternalPosition,
    ExternalPositionEvent,
    HoldingCost,
    MarketValue,
    ProfitLoss,
)


def test_new_event_opens_review_and_scale_in_increments(tmp_path) -> None:
    new = ExternalPositionEvent(
        event_id="e1", event_type="NEW", position_id="pos-a", symbol="005930",
        before_quantity=None, after_quantity="10",
        before_avg_entry=None, after_avg_entry="70000",
    )
    scale = ExternalPositionEvent(
        event_id="e2", event_type="INCREASED", position_id="pos-a", symbol="005930",
        before_quantity="10", after_quantity="15",
        before_avg_entry="70000", after_avg_entry="69000",
    )
    apply_position_events(
        (new,), state_dir=tmp_path, observed_at="2026-08-14T01:00:00+00:00",
        actor="toss-snapshot-consumer",
    )
    apply_position_events(
        (scale,), state_dir=tmp_path, observed_at="2026-08-14T02:00:00+00:00",
        actor="toss-snapshot-consumer",
    )
    rows = apply_position_events(
        (scale,), state_dir=tmp_path, observed_at="2026-08-14T03:00:00+00:00",
        actor="toss-snapshot-consumer",
    )
    assert rows[0]["scale_in_count"] == 2
    assert rows[0]["buy_score_status"] == "PENDING_ANALYSIS"
    assert rows[0]["execution_authority"] == "ADVISORY_ONLY"


def test_ledger_rows_name_the_process_that_wrote_them(tmp_path) -> None:
    """entry-review analysis job actor = the calling process, not a fixed 'toss-poller' string.

    The follow-up split (ARCHITECTURE.md §2) moved ``apply_position_events`` from the credentialed
    poller into the keyless consumer — the analysis-job provenance it submits must say so, and a
    reader consuming an old job file written before the split (``actor='toss-poller'``) must still
    load it (job actor is a free display string, not a validated enum — ``AnalyzeSymbolJob``
    only requires it non-empty).
    """
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore

    new = ExternalPositionEvent(
        event_id="e1", event_type="NEW", position_id="pos-consumer", symbol="005930",
        before_quantity=None, after_quantity="10",
        before_avg_entry=None, after_avg_entry="70000",
    )
    apply_position_events(
        (new,), state_dir=tmp_path, observed_at="2026-08-14T01:00:00+00:00",
        actor="toss-snapshot-consumer",
    )
    store = AnalyzeSymbolJobStore(tmp_path)
    jobs = store.load_all().jobs
    assert len(jobs) == 1
    assert jobs[0].actor == "toss-snapshot-consumer"

    # A job file persisted before the split still loads (actor is unvalidated display text).
    request_id = jobs[0].request_id
    legacy = store.load(request_id)
    assert legacy is not None
    legacy_dict = legacy.to_dict()
    legacy_dict["actor"] = "toss-poller"
    from stockbot.shared.paths import analysis_job_path
    from stockbot.shared.utils.atomic_json import write_json
    write_json(analysis_job_path(tmp_path, request_id), legacy_dict)
    reloaded = store.load(request_id)
    assert reloaded is not None and reloaded.actor == "toss-poller"


def test_action_band_splits_loss_and_gain() -> None:
    loss = advisory_action_band(Decimal("-0.1"), scale_in_count=0)
    gain = advisory_action_band(Decimal("0.1"), scale_in_count=0)
    assert "SCALE_IN" in loss["options"] and "FULL_CUT" in loss["options"]
    assert "ADD" in gain["options"] and "FULL_TAKE" in gain["options"]
    assert loss["execution_authority"] == "ADVISORY_ONLY"


def test_daily_sample_uses_kst_date(tmp_path) -> None:
    snapshot = ExternalBrokerSnapshot(
        schema_version="external_broker_snapshot.v1",
        snapshot_id="snap",
        broker="TOSS",
        account_id="toss_acct_x",
        observed_at="2026-08-13T16:10:00+00:00",
        status="LIVE",
        positions=(),
        cash=ExternalBrokerCash(krw=Decimal("1000"), usd=Decimal("12.5")),
        totals=ExternalBrokerTotals(
            purchase_krw=Decimal("1"), market_krw=Decimal("2"),
            pnl_krw=Decimal("1"), pnl_rate=Decimal("1"),
            daily_pnl_krw=Decimal("0.1"), daily_pnl_rate=Decimal("0.01"),
        ),
    )
    path = write_daily_pnl_sample(
        snapshot, learning_dir=tmp_path, observed_at=snapshot.observed_at,
    )
    assert path.name == "2026-08-14.json"
    assert "12.5" in path.read_text(encoding="utf-8")


def test_live_quote_recomputes_pnl_and_keeps_toss_avg() -> None:
    lane = {
        "items": [{
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930", "name": "삼성전자", "market": "KR", "currency": "KRW",
            "quantity": "10", "current_price": "70000", "actual_avg_entry": "65000",
            "market_value": {"purchase_amount": "650000", "amount": "700000",
                             "amount_after_cost": "699800"},
            "profit_loss": {"amount": "50000", "amount_after_cost": "49800",
                            "rate": "0.0769", "rate_after_cost": "0.0766"},
            "daily_profit_loss": {"amount": "1000", "rate": "0.01"},
            "cost": {"commission": "200", "tax": None},
            "ownership": "MANUAL_EXTERNAL", "execution_authority": "ADVISORY_ONLY",
        }],
        "totals": {"purchase_krw": "650000", "market_krw": "700000", "pnl_krw": "50000",
                   "pnl_rate": "0.0769", "daily_pnl_krw": "1000", "daily_pnl_rate": "0.01"},
    }
    apply_live_quotes_to_lane(lane, {"quotes": {
        "KR_005930": {
            "price": 72000, "valid": True, "stale": False,
            "prev_close": 71000, "asof_utc": "2026-08-14T13:20:00+00:00",
        },
    }})
    row = lane["items"][0]
    assert row["actual_avg_entry"] == "65000"
    assert row["current_price"] == "72000"
    assert row["_price_source"] == "quote_poll"
    assert Decimal(row["profit_loss"]["amount"]) == Decimal("70000")
    assert lane["live_quote_count"] == 1


def test_pnl_windows_need_start_and_today(tmp_path) -> None:
    write_daily_pnl_sample(
        ExternalBrokerSnapshot(
            schema_version="external_broker_snapshot.v1", snapshot_id="snap",
            broker="TOSS", account_id="toss_acct_x",
            observed_at="2026-08-14T01:00:00+00:00", status="LIVE", positions=(),
            cash=ExternalBrokerCash(krw=Decimal("0")),
            totals=ExternalBrokerTotals(
                purchase_krw=Decimal("100"), market_krw=Decimal("110"),
                pnl_krw=Decimal("10"), pnl_rate=Decimal("0.1"),
                daily_pnl_krw=Decimal("1"), daily_pnl_rate=Decimal("0.01"),
            ),
        ),
        learning_dir=tmp_path, observed_at="2026-08-14T01:00:00+00:00",
    )
    windows = summarize_pnl_windows(tmp_path, as_of=date(2026, 8, 14))
    assert windows["week"]["status"] == "INSUFFICIENT"
    assert windows["week"]["sample_count"] == 1


def test_entry_style_is_planned_only_with_prior_evidence() -> None:
    assert classify_entry_style(
        first_seen_at="2026-08-14T01:00:00+00:00",
        analysis_pit="2026-08-13T00:00:00+00:00",
        has_thesis=True,
    ) == "PLANNED"
    assert classify_entry_style(
        first_seen_at="2026-08-14T01:00:00+00:00",
        analysis_pit=None, has_thesis=False,
    ) == "UNKNOWN"


def test_order_upsert_is_idempotent(tmp_path) -> None:
    raw = {
        "orderId": "ord-1", "symbol": "005930", "side": "BUY", "orderType": "LIMIT",
        "timeInForce": "DAY", "status": "FILLED", "quantity": "1", "currency": "KRW",
        "orderedAt": "2026-08-14T10:00:00+09:00",
        "execution": {
            "filledQuantity": "1", "averageFilledPrice": "70000", "filledAmount": "70000",
            "commission": "70", "tax": "0", "filledAt": "2026-08-14T10:01:00+09:00",
            "settlementDate": "2026-08-18",
        },
    }
    assert parse_toss_order(raw)["order_id"] == "ord-1"
    assert upsert_toss_orders(tmp_path, [raw, raw]) == 2
    assert (tmp_path / "toss_orders" / "ord-1.json").is_file()


def test_fifo_realized_pnl_matches_sell_to_earlier_buy() -> None:
    rows = annotate_realized_order_pnl([
        {
            "order_id": "b1", "symbol": "ATOM", "side": "BUY", "status": "FILLED",
            "quantity": "2", "filled_quantity": "2", "average_filled_price": "5",
            "commission": "0.2", "tax": "0", "currency": "USD",
            "filled_at": "2026-08-01T10:00:00+09:00",
        },
        {
            "order_id": "s1", "symbol": "ATOM", "side": "SELL", "status": "FILLED",
            "quantity": "1", "filled_quantity": "1", "average_filled_price": "6",
            "commission": "0.1", "tax": "0", "currency": "USD",
            "filled_at": "2026-08-10T10:00:00+09:00",
        },
        {
            "order_id": "orphan", "symbol": "XYZ", "side": "SELL", "status": "FILLED",
            "quantity": "1", "filled_quantity": "1", "average_filled_price": "9",
            "commission": "0", "tax": "0", "currency": "USD",
            "filled_at": "2026-08-11T10:00:00+09:00",
        },
    ])
    by_id = {row["order_id"]: row for row in rows}
    assert by_id["s1"]["realized_status"] == "REALIZED"
    assert Decimal(by_id["s1"]["realized_pnl"]) == Decimal("0.8")
    assert by_id["orphan"]["realized_status"] == "UNMATCHED"
    assert by_id["orphan"]["realized_pnl"] is None
    view = build_order_history_view(rows, as_of=date(2026, 8, 14))
    month = view["periods"]["month"]["summary"]
    assert month["fill_count"] == 3
    assert month["unmatched_sells"] == 1
    assert Decimal(month["realized_pnl"]["USD"]) == Decimal("0.8")


def test_growth_curve_starts_at_first_fill_and_converts_usd() -> None:
    rows = annotate_realized_order_pnl([
        {
            "order_id": "b1", "symbol": "ATOM", "side": "BUY", "status": "FILLED",
            "quantity": "2", "filled_quantity": "2", "average_filled_price": "5",
            "commission": "0", "tax": "0", "currency": "USD",
            "filled_at": "2026-03-26T10:00:00+09:00",
        },
        {
            "order_id": "s1", "symbol": "ATOM", "side": "SELL", "status": "FILLED",
            "quantity": "1", "filled_quantity": "1", "average_filled_price": "6",
            "commission": "0", "tax": "0", "currency": "USD",
            "filled_at": "2026-04-02T10:00:00+09:00",
        },
    ])
    view = build_order_history_view(rows, as_of=date(2026, 4, 3), usdkrw=Decimal("1400"))
    growth = view["growth"]
    assert growth["status"] == "READY"
    assert growth["first_trade"] == "2026-03-26"
    assert growth["daily"][0]["cumulative_krw"] == "0"
    sold = next(point for point in growth["daily"] if point["date"] == "2026-04-02")
    assert Decimal(sold["realized_krw"]) == Decimal("1400")
    assert Decimal(sold["cumulative_krw"]) == Decimal("1400")
    assert view["periods"]["year"]["summary"]["realized_pnl_krw"] == "1400"
    assert [row["key"] for row in view["months"]] == ["2026-03", "2026-04"]


def test_growth_without_fx_stays_blank_not_zero() -> None:
    rows = annotate_realized_order_pnl([
        {
            "order_id": "s1", "symbol": "ATOM", "side": "SELL", "status": "FILLED",
            "quantity": "1", "filled_quantity": "1", "average_filled_price": "6",
            "commission": "0", "tax": "0", "currency": "USD",
            "filled_at": "2026-04-02T10:00:00+09:00",
        },
        {
            "order_id": "b1", "symbol": "ATOM", "side": "BUY", "status": "FILLED",
            "quantity": "1", "filled_quantity": "1", "average_filled_price": "5",
            "commission": "0", "tax": "0", "currency": "USD",
            "filled_at": "2026-04-01T10:00:00+09:00",
        },
    ])
    view = build_order_history_view(rows, as_of=date(2026, 4, 3), usdkrw=None)
    assert view["growth"]["status"] == "INSUFFICIENT"
    assert view["periods"]["all"]["summary"]["realized_pnl_krw"] is None


def _held(symbol: str, market: str, currency: str, amount: str) -> ExternalPosition:
    value = Decimal(amount)
    return ExternalPosition(
        position_id=f"external_pos_{symbol}", symbol=symbol, name=symbol,
        market=market, currency=currency, quantity=Decimal("1"),
        current_price=value, actual_avg_entry=value,
        market_value=MarketValue(purchase_amount=value, amount=value, amount_after_cost=value),
        profit_loss=ProfitLoss(
            amount=Decimal("0"), amount_after_cost=Decimal("0"),
            rate=Decimal("0"), rate_after_cost=Decimal("0"),
        ),
        daily_profit_loss=DailyProfitLoss(amount=Decimal("0"), rate=Decimal("0")),
        cost=HoldingCost(commission=Decimal("0"), tax=None),
    )


def test_daily_sample_records_each_market_nav_in_its_own_currency(tmp_path) -> None:
    """시장별 성장곡선의 원천: 그 통화 예수금 + 그 시장·그 통화 보유 — 환산 없음, 모르는 예수금은 0 이 아니라 공백."""
    snapshot = ExternalBrokerSnapshot(
        schema_version="external_broker_snapshot.v1", snapshot_id="snap",
        broker="TOSS", account_id="toss_acct_x",
        observed_at="2026-09-27T01:00:00+00:00", status="LIVE",
        positions=(
            _held("005930", "KR", "KRW", "700000"),
            _held("AAPL", "US", "USD", "862.20"),
            _held("ADR", "US", "KRW", "5000"),
        ),
        cash=ExternalBrokerCash(krw=Decimal("1500000"), usd=None),
    )
    path = write_daily_pnl_sample(snapshot, learning_dir=tmp_path, observed_at=snapshot.observed_at)
    body = json.loads(path.read_text(encoding="utf-8"))
    kr, us = body["market_values"]["KR"], body["market_values"]["US"]
    assert kr == {
        "currency": "KRW", "cash": "1500000", "holdings": "700000", "holding_count": 1,
        "excluded_count": 0, "nav": "2200000", "blank_reason": None,
    }
    assert us["holdings"] == "862.20" and us["excluded_count"] == 1
    assert us["cash"] is None and us["nav"] is None
    assert "0 으로 강등하지 않고" in us["blank_reason"]
