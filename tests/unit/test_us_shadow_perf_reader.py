"""미장(US) shadow 실매매 성과 reader (UsShadowPerfReader) 단위 테스트.

국장 ShadowPerfReader 의 US 미러. 소스 = US counterfactual ``trade_events-<date>.jsonl``(net_usd) +
``us_shadow_book.json``(오픈·running realized). fixture 는 실제 US 원장 바이트 스키마를 그대로 미러한다
(원칙 D — 충실 mock). 러너 미가동 = offline-honest·malformed honest-skip·통화=USD(net).
"""
from __future__ import annotations

import json

import pytest

from dashboard.us_shadow_perf_reader import (
    _US_SHADOW_BOOK_FILENAME,
    UsShadowPerfReader,
)

_TS = "2026-07-13T13:30:03.861984+00:00"
_EXIT_TS = "2026-07-13T13:43:09.259246+00:00"


def _entry_event(
    trade_id: str, symbol: str, *, entry=10.0, stop=8.0, qty=100, strategy="US-S01_GAP_CONTINUATION"
) -> dict:
    return {
        "event_id": f"{trade_id}:entry",
        "event_type": "ENTRY_SNAPSHOT",
        "trade_id": trade_id,
        "ts": _TS,
        "payload": {
            "trade_id": trade_id,
            "symbol": symbol,
            "market": "NASDAQ",
            "side": "LONG",
            "entry_decision_ts": _TS,
            "target_qty": qty,
            "entry_avg_fill_price_krw": entry,   # 값은 USD 맥락(필드명은 KR 계약 승계)
            "initial_stop_price_krw": stop,
            "initial_risk_per_share_krw": round(entry - stop, 6),
            "setup_archetype": "EVENT_CONTINUATION",
            "strategy_id": strategy,
            "entry_arrival_price_krw": None,
            "feature_snapshot": {"plan_id": f"2026-07-13_{symbol}_{strategy}", "leg_index": 1},
            "policy_version": None,
        },
        "correction_of": None,
    }


def _fill_event(trade_id: str, symbol: str) -> dict:
    """US FILL payload — ``price``/``qty`` 키(국장 TradeFill 의 price_krw 계약과 불일치)."""
    return {
        "event_id": f"{trade_id}:fill:leg1",
        "event_type": "FILL",
        "trade_id": trade_id,
        "ts": _TS,
        "payload": {"symbol": symbol, "price": 10.0, "qty": 100, "leg_index": 1},
        "correction_of": None,
    }


def _closed_event(
    trade_id: str, *, net_usd: float, exit_price=11.0, qty=100, reason="TAKE_PROFIT"
) -> dict:
    return {
        "event_id": f"{trade_id}:closed",
        "event_type": "TRADE_CLOSED",
        "trade_id": trade_id,
        "ts": _EXIT_TS,
        "payload": {
            "exit_reason": reason,
            "exit_tier": "FINAL",
            "closed_qty": qty,
            "exit_decision_ts": _EXIT_TS,
            "exit_arrival_price_krw": None,
            "exit_avg_fill_price_krw": exit_price,
            "final_stop_price_krw": 8.0,
            "holding_seconds": 600,
            "max_data_age_seconds": None,
            "excursions": None,
            "giveback_r": None,
            "pnl": None,          # US 는 pnl 을 채우지 않고 net_usd 로 손익 전달
            "net_usd": net_usd,
        },
        "correction_of": None,
    }


def _write_ledger(tmp_path, events: list[dict]) -> None:
    part = tmp_path / "ledger" / "counterfactual"
    part.mkdir(parents=True)
    lines = "\n".join(json.dumps(e) for e in events) + "\n"
    (part / "trade_events-2026-07-13.jsonl").write_text(lines, encoding="utf-8")


def _write_book(tmp_path, book: dict) -> None:
    state = tmp_path / "state"
    state.mkdir(parents=True, exist_ok=True)
    (state / _US_SHADOW_BOOK_FILENAME).write_text(json.dumps(book), encoding="utf-8")


def _reader(tmp_path) -> UsShadowPerfReader:
    return UsShadowPerfReader(tmp_path / "ledger", tmp_path / "state", mode="counterfactual")


def _book(positions: list[dict], *, realized: float = -100.0) -> dict:
    return {
        "schema_version": "us_shadow_book.v1",
        "pending": {},
        "positions": {p["trade_id"]: p for p in positions},
        "realized_net_usd_total": realized,
    }


def _pos(trade_id: str, symbol: str, *, avg=10.0, last=11.0, qty=50, stop=9.0, initial_stop=8.0) -> dict:
    return {
        "trade_id": trade_id, "symbol": symbol, "strategy_id": "US-S01_GAP_CONTINUATION",
        "playbook": "EVENT_CONTINUATION", "qty": qty, "avg_price": avg, "stop": stop,
        "initial_stop": initial_stop, "target": 15.0, "time_stop_sessions": 2,
        "entry_trading_date": "2026-07-13", "entry_ts": _TS, "market": "NASDAQ",
        "mfe_price": last, "mae_price": avg, "last_price": last, "last_quote_trading_date": "2026-07-13",
    }


def test_comparison_arm_books_exposed_separately_and_never_merged(tmp_path):
    """F1(owner 2026-09-03): 비교군 arm 보유는 `comparison` 축으로 분리 노출 — 본장부
    open_positions 와 절대 합산하지 않는다(비교군 RPRX 를 본장부 보유로 오인한 실사고 봉쇄)."""
    from trade.shared.utils.atomic_json import write_json

    write_json(tmp_path / "state" / "us_shadow_book.json", _book([]))
    arm = tmp_path / "state" / "comparison_arms" / "deterministic_baseline"
    write_json(arm / "us_shadow_book.json",
               _book([_pos("t-rprx", "RPRX", avg=62.475, last=63.0, qty=128)], realized=12.5))
    (tmp_path / "state" / "comparison_arms" / "broken_arm").mkdir(parents=True)
    (tmp_path / "state" / "comparison_arms" / "broken_arm" / "us_shadow_book.json").write_text(
        "{not json", encoding="utf-8",
    )

    st = _reader(tmp_path).state()

    assert st["open_positions"] == []  # 본장부 0 유지 — 비교군이 새어 들어오지 않는다
    comp = st["comparison"]
    assert list(comp) == ["DETERMINISTIC_BASELINE"]  # 손상 arm 은 honest-skip
    arm_state = comp["DETERMINISTIC_BASELINE"]
    assert arm_state["execution_authority"] == "OBSERVATION_ONLY"
    assert [r["symbol"] for r in arm_state["open_positions"]] == ["RPRX"]
    assert arm_state["open_positions"][0]["qty"] == 128
    assert arm_state["realized_net_usd_total"] == 12.5


def test_comparison_absent_is_empty_not_error(tmp_path):
    st = _reader(tmp_path).state()
    assert st["comparison"] == {}


# ----------------------------------------------------------------- offline
def test_offline_when_no_trade_events(tmp_path):
    st = _reader(tmp_path).state()
    assert st["available"] is False
    assert st["currency"] == "USD"
    assert st["net_available"] is True
    assert st["book_loaded"] is False
    assert st["kpis"]["n_closed"] == 0
    assert st["kpis"]["total_net_usd"] == 0.0
    assert st["kpis"]["realized_net_usd_total"] is None
    assert st["open_positions"] == [] and st["closed_feed"] == []
    assert st["entries"] == {"n_open": 0, "n_closed": 0, "n_total": 0, "n_symbols": 0}
    assert st["entry_denies"]["tracking_status"] == "UNKNOWN"


def test_entry_denies_remain_visible_without_any_trade_events(tmp_path):
    from us_trade.manage.us_entry_deny import UsEntryDenyLedger, UsEntryDenyRecord

    ledger_dir = tmp_path / "ledger" / "counterfactual"
    ledger = UsEntryDenyLedger(ledger_dir)
    assert ledger.record(UsEntryDenyRecord(
        at_utc=_TS,
        trading_date="2026-07-13",
        symbol="NVDA",
        reason="kill_switch_active",
        playbook="52W_HIGH_PULLBACK",
        plan_id="p1",
        strategy_id="US-S02_52W_HIGH_PULLBACK",
        leg_index=1,
        limit_price=99.0,
        observed_price=98.9,
        gate_holds=("kill_switch_active",),
        comparison_arm="LLM_SELECTED",
    )) is True

    st = _reader(tmp_path).state()

    assert st["available"] is False  # 체결 원장과 deny 원장을 같은 성과 표본으로 섞지 않는다.
    deny = st["entry_denies"]
    assert deny["tracking_status"] == "TRACKED"
    assert deny["total"] == 1 and deny["by_reason"] == {"kill_switch_active": 1}
    assert deny["recent"][0]["symbol"] == "NVDA"
    assert deny["recent"][0]["limit_price"] == pytest.approx(99.0)


# ----------------------------------------------------------------- 청산 집계(net USD)
def test_closed_win_and_loss_net_usd(tmp_path):
    events = [
        _entry_event("t1", "AAA"),
        _closed_event("t1", net_usd=100.0, exit_price=11.0, reason="TAKE_PROFIT"),
        _entry_event("t2", "BBB"),
        _closed_event("t2", net_usd=-200.0, exit_price=8.0, reason="PROTECTIVE_STOP_HIT"),
    ]
    _write_ledger(tmp_path, events)
    _write_book(tmp_path, _book([], realized=-100.0))
    st = _reader(tmp_path).state()
    assert st["available"] is True
    k = st["kpis"]
    assert k["n_closed"] == 2
    assert k["total_net_usd"] == pytest.approx(-100.0)   # 100 + (-200)
    assert k["win_rate"] == pytest.approx(0.5)           # 1승 1패
    # net R = net_usd / (1R * qty); 1R = 10-8 = 2, qty = 100 → denom 200 → +0.5, -1.0 → 평균 -0.25
    assert k["avg_net_r"] == pytest.approx(-0.25)
    assert k["realized_net_usd_total"] == pytest.approx(-100.0)
    feed = {r["symbol"]: r for r in st["closed_feed"]}
    assert feed["AAA"]["net_usd"] == pytest.approx(100.0)
    assert feed["AAA"]["net_r"] == pytest.approx(0.5)
    assert feed["AAA"]["exit_reason"] == "TAKE_PROFIT"
    assert feed["AAA"]["holding_min"] == pytest.approx(10.0)
    assert feed["BBB"]["net_usd"] == pytest.approx(-200.0)
    assert feed["BBB"]["net_r"] == pytest.approx(-1.0)
    assert feed["BBB"]["exit_reason"] == "PROTECTIVE_STOP_HIT"


def test_new_closed_record_uses_persisted_actual_fill_r_not_entry_plan_r(tmp_path):
    entry = _entry_event("t1", "AAA", entry=100.0, stop=93.6, qty=60)
    closed = _closed_event("t1", net_usd=480.0, exit_price=108.0, qty=60)
    closed["payload"].update({
        "pnl": {
            "realized_net_pnl_krw": 480.0,
            "realized_r_multiple": 1.0,
        },
        "risk_per_share": 8.0,
        "planned_risk_per_share": 6.4,
        "r_multiple_basis": "REALIZED_ENTRY_MINUS_INITIAL_STOP",
    })
    _write_ledger(tmp_path, [entry, closed])
    _write_book(tmp_path, _book([], realized=480.0))

    st = _reader(tmp_path).state()

    # 구 리더 재계산이면 480/(6.4*60)=1.25로 부풀지만 생산자 실제 R=1.0을 우선한다.
    assert st["kpis"]["avg_net_r"] == pytest.approx(1.0)
    row = st["closed_feed"][0]
    assert row["net_r"] == pytest.approx(1.0)
    assert row["risk_per_share_usd"] == pytest.approx(8.0)
    assert row["plan_risk_per_share_usd"] == pytest.approx(6.4)
    assert row["r_multiple_basis"] == "REALIZED_ENTRY_MINUS_INITIAL_STOP"


# ----------------------------------------------------------------- 오픈 포지션(book flat 스키마)
def test_open_positions_from_book(tmp_path):
    _write_ledger(tmp_path, [_entry_event("t1", "AAA")])  # 청산 없음 → 오픈
    _write_book(tmp_path, _book([_pos("t1", "AAA", avg=10.0, last=11.0, qty=50, initial_stop=8.0)]))
    st = _reader(tmp_path).state()
    assert len(st["open_positions"]) == 1
    p = st["open_positions"][0]
    assert p["symbol"] == "AAA"
    assert p["qty"] == 50
    assert p["avg_price_usd"] == pytest.approx(10.0)
    assert p["last_price_usd"] == pytest.approx(11.0)
    assert p["unrealized_usd"] == pytest.approx(50.0)      # (11-10)*50
    assert p["unrealized_pct"] == pytest.approx(10.0)      # (1/10)*100
    assert p["unrealized_r"] == pytest.approx(0.5)         # (11-10)/(10-8)
    assert st["entries"]["n_open"] == 1


# ----------------------------------------------------------------- book 부재(원장만)
def test_book_absent_ledger_still_aggregates(tmp_path):
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=50.0)])
    # book 파일 미작성
    st = _reader(tmp_path).state()
    assert st["book_loaded"] is False
    assert st["open_positions"] == []                     # book 없으면 오픈 미표시(권위=book)
    assert st["kpis"]["n_closed"] == 1
    assert st["kpis"]["total_net_usd"] == pytest.approx(50.0)
    assert st["kpis"]["realized_net_usd_total"] is None    # book 부재 → 날조 금지


# ----------------------------------------------------------------- fill 필터 + malformed skip
def test_fill_events_filtered_and_malformed_skipped(tmp_path):
    part = tmp_path / "ledger" / "counterfactual"
    part.mkdir(parents=True)
    good = [
        json.dumps(_entry_event("t1", "AAA")),
        json.dumps(_fill_event("t1", "AAA")),          # US price_krw 불일치 fill → reader 가 페어링 전 제외
        "{ this is not json",                            # malformed → honest-skip
        json.dumps(_closed_event("t1", net_usd=100.0)),
    ]
    (part / "trade_events-2026-07-13.jsonl").write_text("\n".join(good) + "\n", encoding="utf-8")
    _write_book(tmp_path, _book([]))
    st = _reader(tmp_path).state()
    assert st["available"] is True
    assert st["kpis"]["n_closed"] == 1                   # entry+closed 페어링(fill/garbage 무해)
    assert st["kpis"]["total_net_usd"] == pytest.approx(100.0)


# ----------------------------------------------------------------- 손상 book fail-soft
def test_corrupt_book_fail_soft(tmp_path):
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=50.0)])
    state = tmp_path / "state"
    state.mkdir(parents=True)
    (state / _US_SHADOW_BOOK_FILENAME).write_text("{ broken", encoding="utf-8")
    st = _reader(tmp_path).state()
    assert st["book_loaded"] is False                    # 손상 → 무raise
    assert st["kpis"]["n_closed"] == 1                   # 원장 집계는 정상
