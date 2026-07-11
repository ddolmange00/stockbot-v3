"""dashboard/shadow_reader.py — 섀도우 원장 집계 + verdict 리포트 로딩.

검증 좌표(원칙 H 경우의 수): FIFO 페어링·부분청산·재매수·오펀 매도·net-of-cost P&L·
entry action look-ahead 게이트·honest-offline·verdict 리포트 최신선택/shape.
shared/ 미접촉(tmp_path만).
"""
from __future__ import annotations

import json
import os

from trade.learn.measurement.event_logs import ENTRY_DECISION_LOG, PAPER_ORDER_LOG

from dashboard.shadow_reader import (
    ShadowReader,
    _eod_date_from_name,
    aggregate_by_action,
    eod_series,
    equity_curve,
    pair_fills,
    shape_over_filter,
    shape_tag_verdict,
    summarize,
)


def _buy(symbol, qty, fill_price, net_cash, ts, run_id="paper-1"):
    return {
        "run_id": run_id, "filled_at_utc": ts, "symbol": symbol, "side": "buy",
        "order_type": "market", "qty": qty, "requested_price": fill_price,
        "fill_price": fill_price, "slippage_krw": 0.0, "commission_krw": 0.0,
        "tax_krw": 0.0, "gross_notional_krw": fill_price * qty, "net_cash_krw": net_cash,
    }


def _sell(symbol, qty, fill_price, net_cash, ts, run_id="paper-1"):
    return {
        "run_id": run_id, "filled_at_utc": ts, "symbol": symbol, "side": "sell",
        "order_type": "market", "qty": qty, "requested_price": fill_price,
        "fill_price": fill_price, "slippage_krw": 0.0, "commission_krw": 0.0,
        "tax_krw": 0.0, "gross_notional_krw": fill_price * qty, "net_cash_krw": net_cash,
    }


# --------------------------------------------------------------------------- #
# pair_fills — net-of-cost 실현손익
# --------------------------------------------------------------------------- #
def test_simple_round_trip_net_of_cost():
    fills = [
        _buy("005930", 10, 1000.0, -10015.0, "2026-06-08T00:00:00+00:00"),
        _sell("005930", 10, 1100.0, 10970.0, "2026-06-08T00:30:00+00:00"),
    ]
    closed, open_legs, anomalies = pair_fills(fills)
    assert len(closed) == 1 and not open_legs
    t = closed[0]
    # net_pnl = (1097.0 - 1001.5) * 10 = 955.0  (net_cash 기반, gross 아님)
    assert t["net_pnl_krw"] == 955.0
    assert t["gross_pnl_krw"] == 1000.0           # 가격만
    assert t["costs_krw"] == 45.0                 # gross - net = 비용 드래그
    assert t["net_pnl_pct"] == 9.55               # 955 / (1000*10) * 100
    assert t["holding_minutes"] == 30.0
    assert anomalies == {"orphan_sells": 0, "orphan_sell_qty": 0, "bad_rows": 0}


def test_loss_trade_sign():
    fills = [
        _buy("A", 5, 2000.0, -10000.0, "2026-06-08T00:00:00+00:00"),
        _sell("A", 5, 1800.0, 8900.0, "2026-06-08T01:00:00+00:00"),
    ]
    closed, _, _ = pair_fills(fills)
    assert closed[0]["net_pnl_krw"] == -1100.0    # 8900 - 10000
    assert closed[0]["net_pnl_pct"] == -11.0


# --------------------------------------------------------------------------- #
# FIFO 멀티leg / 부분청산 / 재매수
# --------------------------------------------------------------------------- #
def test_fifo_two_buys_one_sell_splits():
    fills = [
        _buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:00:00+00:00"),
        _buy("A", 10, 1100.0, -11000.0, "2026-06-08T00:05:00+00:00"),
        _sell("A", 20, 1200.0, 24000.0, "2026-06-08T00:30:00+00:00"),
    ]
    closed, open_legs, _ = pair_fills(fills)
    assert len(closed) == 2 and not open_legs
    # FIFO: 첫 leg(1000) 먼저, 둘째(1100) 다음. sell net per share = 1200.
    assert closed[0]["buy_fill_price"] == 1000.0
    assert closed[0]["net_pnl_krw"] == (1200.0 - 1000.0) * 10
    assert closed[1]["buy_fill_price"] == 1100.0
    assert closed[1]["net_pnl_krw"] == (1200.0 - 1100.0) * 10


def test_partial_exit_leaves_open_leg():
    fills = [
        _buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:00:00+00:00"),
        _sell("A", 4, 1100.0, 4400.0, "2026-06-08T00:30:00+00:00"),
    ]
    closed, open_legs, _ = pair_fills(fills)
    assert len(closed) == 1 and closed[0]["qty"] == 4
    assert len(open_legs) == 1
    assert open_legs[0]["qty_open"] == 6
    assert open_legs[0]["avg_buy_price"] == 1000.0


def test_rebuy_after_full_exit():
    fills = [
        _buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:00:00+00:00"),
        _sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:10:00+00:00"),
        _buy("A", 5, 900.0, -4500.0, "2026-06-08T00:20:00+00:00"),
    ]
    closed, open_legs, _ = pair_fills(fills)
    assert len(closed) == 1
    assert len(open_legs) == 1 and open_legs[0]["qty_open"] == 5


# --------------------------------------------------------------------------- #
# anomaly: 오펀 매도 / bad rows (날조 금지 — 집계, 조용히 버리지 않음)
# --------------------------------------------------------------------------- #
def test_orphan_sell_counted_not_paired():
    fills = [_sell("A", 10, 1000.0, 10000.0, "2026-06-08T00:00:00+00:00")]
    closed, open_legs, anomalies = pair_fills(fills)
    assert not closed and not open_legs
    assert anomalies["orphan_sells"] == 1


def test_oversell_partial_pairs_then_orphan():
    fills = [
        _buy("A", 5, 1000.0, -5000.0, "2026-06-08T00:00:00+00:00"),
        _sell("A", 8, 1100.0, 8800.0, "2026-06-08T00:10:00+00:00"),  # 3 초과 매도
    ]
    closed, open_legs, anomalies = pair_fills(fills)
    assert len(closed) == 1 and closed[0]["qty"] == 5
    assert not open_legs
    assert anomalies["orphan_sells"] == 1


def test_mixed_naive_aware_timestamp_no_crash():
    # 한 쪽 naive, 한 쪽 aware → holding 계산이 TypeError로 죽지 않아야(대시보드 크래시 방지).
    fills = [
        _buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:00:00"),        # naive
        _sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00"),  # aware
    ]
    closed, _, _ = pair_fills(fills)
    assert len(closed) == 1 and closed[0]["holding_minutes"] == 30.0


def test_sign_flipped_buy_is_bad_not_paired():
    # corrupt: 매수 net_cash 양수(부호 깨짐) → 페어링하면 P&L 뒤집힘 → bad_rows.
    fills = [
        _buy("A", 10, 1000.0, 10000.0, "2026-06-08T00:00:00+00:00"),   # net_cash >= 0 (corrupt)
        _sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00"),
    ]
    closed, open_legs, anomalies = pair_fills(fills)
    assert not closed and not open_legs            # corrupt 매수는 leg에 안 들어감
    assert anomalies["bad_rows"] == 1
    assert anomalies["orphan_sells"] == 1          # 매칭할 매수 없음


def test_oversell_exposes_unmatched_qty():
    fills = [
        _buy("A", 5, 1000.0, -5000.0, "2026-06-08T00:00:00+00:00"),
        _sell("A", 5008, 1100.0, 5508800.0, "2026-06-08T00:10:00+00:00"),
    ]
    _, _, anomalies = pair_fills(fills)
    assert anomalies["orphan_sells"] == 1
    assert anomalies["orphan_sell_qty"] == 5003    # 미매칭 규모를 숨기지 않음


def test_bad_rows_counted():
    fills = [
        {"symbol": "A", "side": "buy", "qty": 0, "fill_price": 1000.0, "net_cash_krw": -1.0,
         "filled_at_utc": "x"},  # qty 0
        {"symbol": "A", "side": "buy", "qty": 5, "fill_price": None, "net_cash_krw": -1.0,
         "filled_at_utc": "x"},  # fill_price None
        {"symbol": "A", "side": "hold", "qty": 5, "fill_price": 1.0, "net_cash_krw": 1.0,
         "filled_at_utc": "x"},  # 알 수 없는 side
    ]
    closed, open_legs, anomalies = pair_fills(fills)
    assert not closed and not open_legs
    assert anomalies["bad_rows"] == 3


# --------------------------------------------------------------------------- #
# summarize / aggregate_by_action
# --------------------------------------------------------------------------- #
def test_summarize_winrate_profit_factor():
    closed = [
        {"net_pnl_krw": 100.0, "net_pnl_pct": 1.0, "holding_minutes": 10.0},
        {"net_pnl_krw": -40.0, "net_pnl_pct": -0.4, "holding_minutes": 20.0},
        {"net_pnl_krw": 60.0, "net_pnl_pct": 0.6, "holding_minutes": 30.0},
    ]
    s = summarize(closed, [])
    assert s["closed_count"] == 3 and s["win_count"] == 2 and s["loss_count"] == 1
    assert s["win_rate"] == round(2 / 3, 4)
    assert s["total_net_pnl_krw"] == 120.0
    assert s["gross_win_krw"] == 160.0 and s["gross_loss_krw"] == -40.0
    assert s["profit_factor"] == 4.0
    assert s["avg_holding_minutes"] == 20.0


def test_summarize_empty_is_honest():
    s = summarize([], [])
    assert s["closed_count"] == 0 and s["win_rate"] is None and s["profit_factor"] is None


def test_aggregate_by_action_groups():
    closed = [
        {"entry_action": "ENTER_NOW", "net_pnl_krw": 100.0, "net_pnl_pct": 1.0},
        {"entry_action": "ENTER_NOW", "net_pnl_krw": -50.0, "net_pnl_pct": -0.5},
        {"entry_action": "ENTER_SMALL", "net_pnl_krw": 30.0, "net_pnl_pct": 0.3},
    ]
    agg = aggregate_by_action(closed)
    by = {a["entry_action"]: a for a in agg}
    assert by["ENTER_NOW"]["n"] == 2 and by["ENTER_NOW"]["wins"] == 1 and by["ENTER_NOW"]["losses"] == 1
    assert by["ENTER_NOW"]["total_net_pnl_krw"] == 50.0
    assert by["ENTER_SMALL"]["win_rate"] == 1.0


# --------------------------------------------------------------------------- #
# entry action 조인 — look-ahead 게이트 (매수 이후 결정은 쓰지 않음)
# --------------------------------------------------------------------------- #
def test_entry_action_join_respects_lookahead(tmp_path):
    (tmp_path / PAPER_ORDER_LOG).write_text(
        json.dumps(_buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:10:00+00:00")) + "\n"
        + json.dumps(_sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00")) + "\n",
        encoding="utf-8",
    )
    # 두 ENTER 결정: 하나는 매수 전(00:09 ENTER_SMALL), 하나는 매수 후(00:20 ENTER_NOW=미래).
    (tmp_path / ENTRY_DECISION_LOG).write_text(
        json.dumps({"run_id": "paper-1", "symbol": "A", "action": "ENTER_SMALL",
                    "decided_at_utc": "2026-06-08T00:09:00+00:00"}) + "\n"
        + json.dumps({"run_id": "paper-1", "symbol": "A", "action": "ENTER_NOW",
                      "decided_at_utc": "2026-06-08T00:20:00+00:00"}) + "\n",
        encoding="utf-8",
    )
    reader = ShadowReader(tmp_path, tmp_path)
    led = reader.ledger()
    assert led["closed_trades"][0]["entry_action"] == "ENTER_SMALL"  # 미래 ENTER_NOW 무시


def test_entry_action_unparseable_buy_ts_stays_unknown(tmp_path):
    # buy_ts parse 실패 시 latest fallback 금지(미래 결정 누수 차단) → UNKNOWN.
    (tmp_path / PAPER_ORDER_LOG).write_text(
        json.dumps(_buy("A", 10, 1000.0, -10000.0, "not-a-timestamp")) + "\n"
        + json.dumps(_sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00")) + "\n",
        encoding="utf-8",
    )
    (tmp_path / ENTRY_DECISION_LOG).write_text(
        json.dumps({"run_id": "paper-1", "symbol": "A", "action": "ENTER_NOW",
                    "decided_at_utc": "2026-06-08T05:00:00+00:00"}) + "\n",  # 늦은(미래) 결정
        encoding="utf-8",
    )
    led = ShadowReader(tmp_path, tmp_path).ledger()
    assert led["closed_trades"][0]["entry_action"] == "UNKNOWN"


def test_entry_action_unknown_when_no_decision(tmp_path):
    (tmp_path / PAPER_ORDER_LOG).write_text(
        json.dumps(_buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:10:00+00:00")) + "\n"
        + json.dumps(_sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00")) + "\n",
        encoding="utf-8",
    )
    reader = ShadowReader(tmp_path, tmp_path)
    assert reader.ledger()["closed_trades"][0]["entry_action"] == "UNKNOWN"


# --------------------------------------------------------------------------- #
# honest-offline (파일 부재 → 절대 raise/날조 안 함)
# --------------------------------------------------------------------------- #
def test_reader_offline_no_files(tmp_path):
    reader = ShadowReader(tmp_path / "nope", tmp_path / "nope")
    state = reader.state()
    assert state["schema_version"] == "shadow_dashboard.v1"
    assert state["data_status"] == {
        "ledger": "offline", "over_filter": "offline",
        "tag_verdict": "offline", "performance_series": "offline",
    }
    assert state["ledger"]["has_data"] is False
    assert state["ledger"]["summary"]["closed_count"] == 0
    assert state["over_filter"] is None and state["tag_verdict"] is None


def test_reader_live_ledger(tmp_path):
    (tmp_path / PAPER_ORDER_LOG).write_text(
        json.dumps(_buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:00:00+00:00")) + "\n"
        + json.dumps(_sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00")) + "\n",
        encoding="utf-8",
    )
    state = ShadowReader(tmp_path, tmp_path).state()
    assert state["data_status"]["ledger"] == "live"
    assert state["ledger"]["summary"]["closed_count"] == 1
    assert state["ledger"]["summary"]["total_net_pnl_krw"] == 1000.0


# --------------------------------------------------------------------------- #
# equity_curve (P1-4) — 일별 실현 + 누적 곡선
# --------------------------------------------------------------------------- #
def _closed(net, exit_at):
    return {"net_pnl_krw": net, "exit_at_utc": exit_at}


def test_equity_curve_buckets_by_day_and_accumulates():
    closed = [
        _closed(100.0, "2026-06-08T00:30:00+00:00"),
        _closed(-40.0, "2026-06-08T06:00:00+00:00"),  # 같은 날 → 합산
        _closed(25.0, "2026-06-09T01:00:00+00:00"),   # 다음 날
    ]
    curve = equity_curve(closed)
    assert [r["date"] for r in curve] == ["2026-06-08", "2026-06-09"]
    assert curve[0]["realized_pnl_krw"] == 60.0       # 100 - 40
    assert curve[0]["closed_count"] == 2
    assert curve[0]["cumulative_pnl_krw"] == 60.0
    assert curve[1]["realized_pnl_krw"] == 25.0
    assert curve[1]["closed_count"] == 1
    assert curve[1]["cumulative_pnl_krw"] == 85.0     # 60 + 25 = 누적


def test_equity_curve_empty_when_no_closed():
    assert equity_curve([]) == []


def test_equity_curve_skips_timestampless_closed():
    # exit_at_utc 부재/짧음 = 시간축에 못 놓음 → 곡선 제외(날조 금지, docstring 표면화). None net→0 가드.
    closed = [
        _closed(50.0, "2026-06-08T00:30:00+00:00"),
        _closed(999.0, None),
        _closed(7.0, "bad"),
        {"exit_at_utc": "2026-06-08T07:00:00+00:00"},  # net_pnl_krw 부재 → 0 취급
    ]
    curve = equity_curve(closed)
    assert len(curve) == 1
    assert curve[0]["date"] == "2026-06-08"
    assert curve[0]["realized_pnl_krw"] == 50.0
    assert curve[0]["closed_count"] == 2  # 50짜리 + net 부재(0)짜리 = 같은 날 2건


def test_ledger_exposes_pnl_curve(tmp_path):
    # ledger()가 FULL closed에서 곡선을 산출해 노출(상한 미적용) — 라우트가 읽는 키.
    (tmp_path / PAPER_ORDER_LOG).write_text(
        json.dumps(_buy("A", 10, 1000.0, -10000.0, "2026-06-08T00:00:00+00:00")) + "\n"
        + json.dumps(_sell("A", 10, 1100.0, 11000.0, "2026-06-08T00:30:00+00:00")) + "\n",
        encoding="utf-8",
    )
    led = ShadowReader(tmp_path, tmp_path).ledger()
    assert "pnl_curve" in led
    assert led["pnl_curve"] == [{
        "date": "2026-06-08", "realized_pnl_krw": 1000.0,
        "cumulative_pnl_krw": 1000.0, "closed_count": 1,
    }]


# --------------------------------------------------------------------------- #
# verdict 리포트 로딩 — 최신선택(mtime) + shape
# --------------------------------------------------------------------------- #
def test_latest_eod_report_by_mtime(tmp_path):
    old = tmp_path / "KR_eod_2026-06-04.json"
    new = tmp_path / "KR_eod_abc123_20260605.json"
    old.write_text(json.dumps({"label": "OLD", "total_rejects": 1, "per_gate": []}), encoding="utf-8")
    new.write_text(json.dumps({
        "label": "NEW", "total_rejects": 100, "missed_rejects": 10,
        "rejected_missed_rate": 0.1, "universe_opportunity_rate": 0.12,
        "accepted_hit_rate": 0.2, "baseline": {"universe_size": 1000, "accepted_count": 5, "rejected_count": 995},
        "per_gate": [{"gate": "universe_filter", "is_hard": True, "blocked_count": 80,
                      "missed_count": 8, "good_count": 50, "recoverable_missed_per_100_admitted": 10.0}],
    }), encoding="utf-8")
    # new를 더 최근 mtime으로.
    os.utime(old, (1000, 1000))
    os.utime(new, (2000, 2000))
    of = ShadowReader(tmp_path, tmp_path).over_filter()
    assert of["label"] == "NEW" and of["total_rejects"] == 100
    assert of["per_gate"][0]["gate"] == "universe_filter"
    assert of["baseline"]["universe_size"] == 1000


def test_tag_verdict_shape_sorts_by_lift():
    report = {
        "label": "KR_tag_verdict", "total_candidates": 20, "overall_hit_rate": 0.1,
        "candidate_dates": 2, "git_shas": ["a", "b"],
        "per_tag": [
            {"tag": "LOW", "n": 4, "hits": 0, "hit_rate": 0.0, "lift": 0.0},
            {"tag": "HIGH", "n": 4, "hits": 1, "hit_rate": 0.25, "lift": 2.5},
        ],
    }
    shaped = shape_tag_verdict(report, "f.json")
    assert shaped["per_tag"][0]["tag"] == "HIGH"  # lift 내림차순
    assert shaped["source_file"] == "f.json"


def test_eod_date_from_name_both_formats():
    assert _eod_date_from_name("KR_eod_2026-06-05.json") == "2026-06-05"
    assert _eod_date_from_name("KR_eod_446783b_20260604.json") == "2026-06-04"
    assert _eod_date_from_name("no_date_here.json") is None


def test_performance_series_dedups_by_date_and_sorts(tmp_path):
    # 같은 날(06-04) 두 리포트 → 최신 mtime만. 날짜순 오름차순.
    (tmp_path / "KR_eod_2026-06-05.json").write_text(json.dumps({
        "accepted_hit_rate": 0.2, "universe_opportunity_rate": 0.13,
        "rejected_missed_rate": 0.11, "total_rejects": 2516, "missed_rejects": 288}), encoding="utf-8")
    older_0604 = tmp_path / "KR_eod_aaa_20260604.json"
    newer_0604 = tmp_path / "KR_eod_2026-06-04.json"
    older_0604.write_text(json.dumps({"accepted_hit_rate": 0.99}), encoding="utf-8")  # stale dup
    newer_0604.write_text(json.dumps({"accepted_hit_rate": 0.0, "universe_opportunity_rate": 0.30}), encoding="utf-8")
    os.utime(older_0604, (1000, 1000))
    os.utime(newer_0604, (2000, 2000))
    series = eod_series(tmp_path)
    assert [r["date"] for r in series] == ["2026-06-04", "2026-06-05"]  # 정렬
    assert series[0]["accepted_hit_rate"] == 0.0                        # 06-04 최신 dup 채택(0.99 아님)
    assert series[1]["total_rejects"] == 2516


def test_performance_series_empty(tmp_path):
    assert eod_series(tmp_path) == []
    assert ShadowReader(tmp_path, tmp_path).state()["data_status"]["performance_series"] == "offline"


def test_shape_over_filter_missing_fields_are_none_not_zero():
    shaped = shape_over_filter({"label": "X"}, "x.json")
    assert shaped["total_rejects"] is None and shaped["per_gate"] == []
    assert shaped["rejected_missed_rate"] is None
    assert shaped["baseline"] is None  # baseline 부재 → None(0 날조 금지)
