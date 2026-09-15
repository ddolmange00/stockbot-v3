"""US 라이브 주문 러너(U5) — 안전 불변식 전수: rt_cd=0≠체결·submit 예외 freeze·daily-loss kill·
boot HALT(귀속불가)·EXIT-always·F4 resolve. 실 브로커 콜 0(fake client + 모듈 함수 monkeypatch)."""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

import stockbot.app.us_order_runner as R
from stockbot.app.us_order_runner import (
    UsLiveClients,
    UsLivePosition,
    UsOrderLoopHalt,
    UsOrderRunnerState,
    UsWorkingOrder,
    _churn_plan,
    _submit_exit,
    _submit_plan_legs,
    run_us_order_loop,
    us_boot_rehydrate_or_halt,
    us_order_tick,
)
from stockbot.entry.tranche_plan import build_tranche_plan
from stockbot.execution.us_kis_order_client import UsOrderAck
from stockbot.execution.us_order_churn import ChurnGuard
from stockbot.execution.us_order_query import UsFill, UsHolding, UsOpenOrder
from stockbot.execution.us_order_state import UsOrderEvent, UsOrderState, UsOrderStateMachine
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.kis_us_quote_feed import UsQuote
from stockbot.portfolio.us_cash_ledger import UsCashLedger, _LedgerPos
from stockbot.risk.kill_switch import read_active
from stockbot.scenario.us_scenario import UsScenario
from stockbot.shared.utils.env_loader import Settings

_TS = "2026-07-13T15:00:00+00:00"
_NOW = datetime(2026, 7, 13, 15, 0, tzinfo=UTC)  # Monday 11:00 ET → REGULAR


# ── fakes ────────────────────────────────────────────────────────────────────────


class FakeOrder:
    def __init__(self, raise_on=frozenset()):
        self.raise_on = set(raise_on)
        self.buys: list = []
        self.sells: list = []
        self.cancels: list = []
        self._n = 0

    def _ack(self, tag: str) -> UsOrderAck:
        self._n += 1
        return UsOrderAck(order_id=f"{tag}{self._n}", org_no="org", ord_time="090000")

    def submit_buy(self, symbol, qty, *, excd, limit_price, order_type):
        if "buy" in self.raise_on:
            raise RuntimeError("buy-boom")
        a = self._ack("B")
        self.buys.append((symbol, qty, limit_price, a.order_id))
        return a

    def submit_sell(self, symbol, qty, *, excd, limit_price, order_type):
        if "sell" in self.raise_on:
            raise RuntimeError("sell-boom")
        a = self._ack("S")
        self.sells.append((symbol, qty, limit_price, a.order_id))
        return a

    def cancel(self, order_id, *, symbol, excd):
        if "cancel" in self.raise_on:
            raise RuntimeError("cancel-boom")
        self.cancels.append(order_id)
        return UsOrderAck(order_id, "org", "090000")


def _clients(order=None):
    return UsLiveClients(read=object(), order=order or FakeOrder(), cano="C", acnt_pd="01")


def _settings(tmp_path, **over):
    """틱 settings — 4개 US data 루트를 전부 tmp 로 격리(실 저장소 오염 차단).

    ``us_order_tick`` 은 매 틱 ``_journal_emit`` 으로 TradeEvent 원장을 쓰고, 그 경로는
    ``settings.get("US_DATA_LEDGER_DIR", US_DATA_LEDGER_DIR)`` 이라 키가 없으면 **실 저장소**
    ``data/us/ledger/live/`` 로 폴백한다(us_order_runner.py:949). 그 폴백은 프로덕션
    ``main()`` 이 의존하는 정상 규약이므로(env 에 키 없음 — us_shadow_runner:506·
    us_scan_runner:98 동형), 격리 책임은 호출부(=테스트)에 있다. 실제로 이 모듈이
    ``data/us/ledger/live/trade_events-2026-07-13.jsonl`` 에 합성 체결 188행을 누적시켰다
    (KR SC-0 스냅샷 오염의 US 쌍둥이). state 루트도 같은 폴백 구조라 함께 격리한다.
    """
    base = {
        "US_LIVE_EXIT_AGGRESSION_PCT": "0.3", "US_LIVE_STALE_SESSIONS": "3",
        "US_LIVE_MAX_SCENARIOS": "10", "US_LIVE_MAX_GROSS_PCT": "100.0",
        "US_LIVE_MAX_OPEN_RISK_PCT": "2.0", "US_LIVE_RISK_PCT": "0.5",
        "US_LIVE_MAX_POSITION_PCT": "20.0", "US_LIVE_POLL_SEC": "0.0",
        "US_DATA_OBSERVE_DIR": "/nonexistent-observe",  # 후보 파일 없음 → entry no-op
        "US_DATA_LEDGER_DIR": str(tmp_path / "us-ledger"),
        "US_DATA_STATE_DIR": str(tmp_path / "us-state"),
    }
    base.update(over)
    return Settings(base, "test")


def _live_journal_path(tmp_path):
    """``_settings`` 가 주입한 tmp 원장의 live 파티션 경로(격리 검증용)."""
    return tmp_path / "us-ledger" / "live" / "trade_events-2026-07-13.jsonl"


def _patch(monkeypatch, *, fills=(), open_orders=(), holdings=(), quotes=None):
    quotes = quotes or {}
    monkeypatch.setattr(R, "fetch_fills", lambda *a, **k: tuple(fills))
    monkeypatch.setattr(R, "fetch_open_orders", lambda *a, **k: tuple(open_orders))
    monkeypatch.setattr(R, "fetch_holdings", lambda *a, **k: tuple(holdings))

    def _q(client, symbol, **k):
        px = quotes.get(symbol)
        if not px:
            return None
        return UsQuote(symbol=symbol, excd="NAS", last=px, base=px, diff=0.0, rate=0.0,
                       tvol=0.0, tamt=0.0, zdiv=2, ordy="")

    monkeypatch.setattr(R, "fetch_us_quote", _q)


def _ack_order(osm, oid, sym, qty):
    osm.create(oid, sym, qty)
    osm.apply(oid, UsOrderEvent.SUBMIT, at_utc=_TS)
    osm.apply(oid, UsOrderEvent.ACK, at_utc=_TS)


def _buy_wo(oid="B1", sym="AAPL", qty=10, price=100.0, stop=90.0):
    return UsWorkingOrder(order_id=oid, symbol=sym, side="BUY", plan_id="p1", leg_index=1,
                          target_qty=qty, limit_price=price, excd="NASD", plan_stop=stop,
                          target=120.0, time_stop_sessions=5, strategy_id="S01", playbook="gap",
                          trading_date="2026-07-13", submitted_ts=_TS)


def _ledger(tmp_path, cash=100_000.0):
    return UsCashLedger(path=tmp_path / "ledger.json", cash_usd=cash, peak_equity_usd=cash)


def _scenario():
    plan = build_tranche_plan(
        plan_id="p1", symbol="AAPL", ladder_prices=[100.0, 95.0], plan_stop=90.0,
        total_risk_budget_krw=500.0, account_equity=100_000.0, created_at_utc=_TS,
    )
    assert plan is not None
    return UsScenario(symbol="AAPL", strategy_id="S01", playbook="gap", plan=plan,
                      target=120.0, time_stop_sessions=5, trading_date="2026-07-13")


def _pos(sym="AAPL", qty=10, avg=100.0, stop=95.0, target=120.0):
    return UsLivePosition(trade_id="t1", symbol=sym, strategy_id="S01", playbook="gap", qty=qty,
                          avg_price=avg, stop=stop, initial_stop=stop, target=target,
                          time_stop_sessions=5, entry_trading_date="2026-07-10", entry_ts=_TS,
                          market="NASDAQ")


# ── ★ postmortem 불변식: rt_cd=0(접수) ≠ 체결 ──────────────────────────────────────


def test_ack_without_ccnl_is_not_a_fill(monkeypatch, tmp_path):
    """resting BUY 가 ACKNOWLEDGED(rt_cd=0) 이고 ccnl 에 체결이 없으면 → 포지션·현금 무변동."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo()
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    ledger = _ledger(tmp_path)
    _patch(monkeypatch, fills=(),
           open_orders=(UsOpenOrder("B1", "", "AAPL", "02", 10, 0, 10, "", "NASD"),),
           quotes={"AAPL": 100.0})
    us_order_tick(osm, state, ledger, ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)
    assert osm.state_of("B1") is UsOrderState.ACKNOWLEDGED   # 여전히 resting·미체결
    assert "AAPL" not in state.positions
    assert ledger.cash_usd == pytest.approx(100_000.0)       # 현금 무변동


def test_ccnl_fill_creates_position_and_deducts_cash(monkeypatch, tmp_path):
    """ccnl ft_ccld_qty 누적이 관측될 때만 FILL — 포지션 생성 + 현금 차감(체결가=ccnl 진실)."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo()
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    ledger = _ledger(tmp_path)
    _patch(monkeypatch,
           fills=(UsFill("B1", "AAPL", 10, 99.5, "02", "체결", ""),),
           open_orders=(), quotes={"AAPL": 100.0})
    us_order_tick(osm, state, ledger, ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)
    assert osm.state_of("B1") is UsOrderState.FILLED
    assert state.positions["AAPL"].qty == 10
    assert state.positions["AAPL"].avg_price == pytest.approx(99.5)
    assert ledger.cash_usd < 100_000.0                       # 현금 차감됨
    assert "B1" not in state.working_orders                  # terminal 정리


# ── submit 예외 = never assume flat → sentinel UNKNOWN freeze ─────────────────────


def test_submit_buy_exception_freezes_entries(tmp_path):
    osm = UsOrderStateMachine()
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    order = FakeOrder(raise_on={"buy"})
    ok = _submit_plan_legs(osm, state, ChurnGuard(), _clients(order), _scenario(), "NASD",
                           trading_date="2026-07-13", now_iso=_TS, now_epoch=0.0)
    assert ok is False
    assert osm.blocks_new_entries() is True     # sentinel UNKNOWN → 신규 진입 freeze
    assert state.working_orders == {}           # ODNO 없어 working 미기록(naked 오판 차단)
    assert order.buys == []


def test_submit_plan_legs_records_working_orders_by_odno(tmp_path):
    osm = UsOrderStateMachine()
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    order = FakeOrder()
    ok = _submit_plan_legs(osm, state, ChurnGuard(), _clients(order), _scenario(), "NASD",
                           trading_date="2026-07-13", now_iso=_TS, now_epoch=0.0)
    assert ok is True
    buys = [w for w in state.working_orders.values() if w.side == "BUY"]
    assert len(order.buys) == len(buys) >= 1
    for w in buys:
        assert osm.state_of(w.order_id) is UsOrderState.ACKNOWLEDGED  # rt_cd=0=접수(미체결)
    assert not osm.blocks_new_entries()


# ── daily-loss/DD auto-kill ────────────────────────────────────────────────────


def test_daily_loss_breach_flag(monkeypatch, tmp_path):
    ledger = UsCashLedger(path=tmp_path / "l.json", cash_usd=0.0,
                          positions={"AAPL": _LedgerPos(100, 100.0)},
                          day_anchor_date="2026-07-13", day_anchor_equity_usd=10_000.0,
                          peak_equity_usd=10_000.0)
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=100)
    _patch(monkeypatch, quotes={"AAPL": 96.0})   # equity 9600 = -4% ≥ 3%
    report = us_order_tick(UsOrderStateMachine(), state, ledger, ChurnGuard(), _clients(),
                           UsTradingCalendar(), _settings(tmp_path), now=_NOW, kill_active=False)
    assert report["assess"]["breach"] is True
    assert "daily_loss" in report["assess"]["breach_reason"]


def test_loop_activates_killswitch_on_breach(monkeypatch, tmp_path):
    ledger = UsCashLedger(path=tmp_path / "l.json", cash_usd=0.0,
                          positions={"AAPL": _LedgerPos(100, 100.0)},
                          day_anchor_date="2026-07-13", day_anchor_equity_usd=10_000.0,
                          peak_equity_usd=10_000.0)
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=100)
    kill_path = tmp_path / "kill.json"
    _patch(monkeypatch, quotes={"AAPL": 96.0})
    assert read_active(kill_path) is False
    rc = run_us_order_loop(UsOrderStateMachine(), state, ledger, ChurnGuard(), _clients(),
                           UsTradingCalendar(), _settings(tmp_path), kill_path=kill_path, loop=False,
                           now_fn=lambda: _NOW)
    assert rc == 0
    assert read_active(kill_path, now=_NOW) is True        # auto-kill 파일 write
    # STR-5: US auto-kill 도 KR 과 같은 자동 해제 계약 — 다음 US 거래일 **개장**(09:30 ET).
    payload = json.loads(kill_path.read_text(encoding="utf-8"))
    assert payload["auto_release_at"] == "2026-07-14T13:30:00+00:00"
    assert read_active(kill_path, now=datetime(2026, 7, 14, 13, 30, tzinfo=UTC)) is False


def test_drawdown_warns_without_blocking_entries_or_killing(monkeypatch, tmp_path):
    """STR-5(safety-audit S2-2): 누적 DD 는 US 에서도 **차단·kill 이 아니라 경고**다.

    구 코드는 KR 이 DD hard block 을 버린 슬라이스에서 US 만 임계를 8% 로 조이고 차단 + **무기한**
    auto-kill 을 유지했다 — 같은 계좌·단일 장부인데 한 시장은 경고, 다른 시장은 정지였다."""
    ledger = UsCashLedger(path=tmp_path / "l.json", cash_usd=0.0,
                          positions={"AAPL": _LedgerPos(100, 100.0)},
                          day_anchor_date="2026-07-13", day_anchor_equity_usd=9_100.0,
                          peak_equity_usd=10_000.0)
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=100)
    kill_path = tmp_path / "kill.json"
    _patch(monkeypatch, quotes={"AAPL": 90.0})   # equity 9000 = peak 대비 -10% DD, 일손실 -1.1%
    rc = run_us_order_loop(UsOrderStateMachine(), state, ledger, ChurnGuard(), _clients(),
                           UsTradingCalendar(), _settings(tmp_path), kill_path=kill_path, loop=False,
                           now_fn=lambda: _NOW)

    assert rc == 0
    assert read_active(kill_path, now=_NOW) is False   # DD 는 kill 하지 않는다
    agenda = sorted((tmp_path / "us-ledger" / "live").glob("review_agenda-*.jsonl"))
    assert agenda, "DD 경고가 회고 의제 원장에 남지 않았다(차단 안 하는 한도는 기록이 유일한 흔적)"
    row = json.loads(agenda[0].read_text(encoding="utf-8").splitlines()[0])
    assert row["kind"] == "cumulative_drawdown" and row["source"] == "order"
    assert row["value_pct"] == pytest.approx(10.0, abs=0.01)


def test_drawdown_alone_does_not_gate_entries(monkeypatch, tmp_path):
    """DD 축이 진입 게이트에서 빠졌다 — breach 는 일손실 전용."""
    ledger = UsCashLedger(path=tmp_path / "l.json", cash_usd=0.0,
                          positions={"AAPL": _LedgerPos(100, 100.0)},
                          day_anchor_date="2026-07-13", day_anchor_equity_usd=9_100.0,
                          peak_equity_usd=10_000.0)
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=100)
    _patch(monkeypatch, quotes={"AAPL": 90.0})
    report = us_order_tick(UsOrderStateMachine(), state, ledger, ChurnGuard(), _clients(),
                           UsTradingCalendar(), _settings(tmp_path), now=_NOW, kill_active=False)
    assert report["assess"]["breach"] is False
    assert report["assess"]["dd_warn"] is True
    assert report["entry"].get("reason") != "risk_breach"


# ── boot rehydrate = 귀속불가 HALT (fail-closed) ─────────────────────────────────


def test_boot_halts_on_ghost_order(monkeypatch, tmp_path):
    _patch(monkeypatch, open_orders=(UsOpenOrder("X9", "", "AAPL", "02", 10, 0, 10, "", "NASD"),))
    with pytest.raises(UsOrderLoopHalt, match="유령"):
        us_boot_rehydrate_or_halt(UsOrderStateMachine(), UsOrderRunnerState(path=tmp_path / "s.json"),
                                  _clients(), local_yyyymmdd="20260713", at_utc=_TS)


def test_boot_halts_on_position_mismatch(monkeypatch, tmp_path):
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=10)
    _patch(monkeypatch, holdings=(UsHolding("AAPL", 5, 5, 100.0),))  # 브로커 5 ≠ durable 10
    with pytest.raises(UsOrderLoopHalt, match="귀속불가"):
        us_boot_rehydrate_or_halt(UsOrderStateMachine(), state, _clients(),
                                  local_yyyymmdd="20260713", at_utc=_TS)


def test_boot_ok_when_matched(monkeypatch, tmp_path):
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=10)
    state.working_orders["B1"] = _buy_wo()
    _patch(monkeypatch,
           open_orders=(UsOpenOrder("B1", "", "AAPL", "02", 10, 0, 10, "", "NASD"),),
           holdings=(UsHolding("AAPL", 10, 10, 100.0),))
    osm = UsOrderStateMachine()
    us_boot_rehydrate_or_halt(osm, state, _clients(), local_yyyymmdd="20260713", at_utc=_TS)
    assert osm.state_of("B1") is UsOrderState.ACKNOWLEDGED  # durable working 재구성


# ── EXIT-always + entry gating ───────────────────────────────────────────────────


def test_kill_active_gates_entry_but_exit_still_submits(monkeypatch, tmp_path):
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=10, stop=95.0)     # stop 95
    order = FakeOrder()
    ledger = _ledger(tmp_path)
    _patch(monkeypatch, quotes={"AAPL": 94.0})            # stop 관통
    report = us_order_tick(UsOrderStateMachine(), state, ledger, ChurnGuard(),
                           _clients(order), UsTradingCalendar(), _settings(tmp_path),
                           now=_NOW, kill_active=True)
    assert report["entry"].get("gated") is True
    assert report["entry"]["reason"] == "kill_active"
    assert len(order.sells) == 1                          # EXIT-always: kill 에도 청산 발주
    assert state.has_working_sell("AAPL")


def test_target_reached_submits_exit(monkeypatch, tmp_path):
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.positions["AAPL"] = _pos(qty=10, stop=95.0, target=120.0)
    order = FakeOrder()
    _patch(monkeypatch, quotes={"AAPL": 121.0})           # target 도달
    us_order_tick(UsOrderStateMachine(), state, _ledger(tmp_path), ChurnGuard(),
                  _clients(order), UsTradingCalendar(), _settings(tmp_path), now=_NOW, kill_active=False)
    assert len(order.sells) == 1


def test_invalidated_resting_buy_cancelled(monkeypatch, tmp_path):
    """포지션 없이 plan_stop 관통 관측 → resting BUY 취소(죽은 thesis 진입 금지)."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo(stop=90.0)
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    order = FakeOrder()
    _patch(monkeypatch,
           open_orders=(UsOpenOrder("B1", "", "AAPL", "02", 10, 0, 10, "", "NASD"),),
           quotes={"AAPL": 89.0})                          # plan_stop 90 관통
    us_order_tick(osm, state, _ledger(tmp_path), ChurnGuard(), _clients(order),
                  UsTradingCalendar(), _settings(tmp_path), now=_NOW, kill_active=False)
    assert "B1" in order.cancels
    assert osm.state_of("B1") is UsOrderState.PENDING_CANCEL


# ── F4 through reconcile (UNKNOWN → ccnl resolve) ────────────────────────────────


def test_reconcile_resolves_unknown_via_ccnl(monkeypatch, tmp_path):
    """working BUY 가 nccs 에서 사라졌지만 ccnl 에 체결 → UNKNOWN 경유 resolve(cum 정합·포지션 생성)."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo(qty=10)
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    ledger = _ledger(tmp_path)
    # 이 틱: ccnl 은 체결 안 보이고(지연) nccs 에도 없음 → UNKNOWN, 다음 자료에서 resolve.
    # 한 틱에서 재현: apply_fills 가 못 채우게 fills=() → reconcile_open_orders 가 UNKNOWN →
    # 하지만 같은 틱 ccnl_cum 도 0 이라 resolve_to=CANCELLED(0 체결). 별도로 지연-체결 틱을 본다.
    _patch(monkeypatch, fills=(), open_orders=(), quotes={"AAPL": 100.0})
    us_order_tick(osm, state, ledger, ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)
    # nccs·ccnl 모두 비어 있으니 UNKNOWN→CANCELLED(0 체결)·포지션 없음.
    assert "AAPL" not in state.positions
    assert "B1" not in state.working_orders   # terminal(CANCELLED) 정리


def test_reconcile_unknown_with_late_ccnl_fill(monkeypatch, tmp_path):
    """nccs 에 없지만 ccnl 에 체결 진실 → apply_fills 가 ACKNOWLEDGED→FILLED(UNKNOWN 미경유)."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo(qty=10)
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    ledger = _ledger(tmp_path)
    _patch(monkeypatch,
           fills=(UsFill("B1", "AAPL", 10, 99.0, "02", "체결", ""),),
           open_orders=(), quotes={"AAPL": 100.0})
    us_order_tick(osm, state, ledger, ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)
    assert osm.state_of("B1") is UsOrderState.FILLED
    assert state.positions["AAPL"].qty == 10


# ── 검수 픽스 pin (safety-auditor 2026-07-13) ────────────────────────────────────


def test_s2_1_unknown_still_in_broker_is_readopted_not_cancelled(monkeypatch, tmp_path):
    """S2-1: cancel 미도달 등으로 UNKNOWN 이 됐지만 아직 nccs 에 resting 이면 → terminal 조기 resolve
    금지, ACKNOWLEDGED 재입양(naked resting 차단)."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo(qty=10)
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    osm.apply("B1", UsOrderEvent.MARK_UNKNOWN, at_utc=_TS)  # cancel-exc 경로 시뮬
    assert osm.state_of("B1") is UsOrderState.UNKNOWN
    _patch(monkeypatch, fills=(),
           open_orders=(UsOpenOrder("B1", "", "AAPL", "02", 10, 0, 10, "", "NASD"),),  # 여전히 resting
           quotes={"AAPL": 100.0})
    us_order_tick(osm, state, _ledger(tmp_path), ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)
    assert osm.state_of("B1") is UsOrderState.ACKNOWLEDGED   # 재입양(CANCELLED 아님)
    assert "B1" in state.working_orders                       # 계속 추적
    assert osm.blocks_new_entries() is False                  # false-freeze 해제


def test_s2_1_unknown_gone_from_broker_resolves_terminal(monkeypatch, tmp_path):
    """대조군: nccs 에도 없으면(진짜 소멸) 종전대로 CANCELLED(0 체결) resolve."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo(qty=10)
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    osm.apply("B1", UsOrderEvent.MARK_UNKNOWN, at_utc=_TS)
    _patch(monkeypatch, fills=(), open_orders=(), quotes={"AAPL": 100.0})  # broker 에 없음
    us_order_tick(osm, state, _ledger(tmp_path), ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)
    assert "B1" not in state.working_orders                   # CANCELLED terminal 정리


def test_s2_2_exit_churn_intent_released_symmetric_key(tmp_path):
    """S2-2: 청산 churn 의 mark 키와 release 키가 대칭 → 청산 terminal 후 재청산 허용(영구 차단 아님)."""
    osm = UsOrderStateMachine()
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    churn = ChurnGuard()
    pos = _pos()
    _submit_exit(osm, state, churn, _clients(FakeOrder()), pos, limit_price=90.0, reason="stop",
                 now_iso=_TS, trading_date="2026-07-13", actions=[])
    plan_key = _churn_plan(f"exit:{pos.trade_id}", 0)
    assert churn.allow(pos.symbol, "SELL", plan_key, now=0.0)[0] is False   # 발주 중 = 잠김
    # _reconcile 의 terminal release 를 동일 키 규칙으로 재현
    wo = next(w for w in state.working_orders.values() if w.side == "SELL")
    churn.release_intent(wo.symbol, wo.side, _churn_plan(wo.plan_id, wo.leg_index))
    assert churn.allow(pos.symbol, "SELL", plan_key, now=0.0)[0] is True    # 해제 → 재청산 허용


def test_s3_1_in_loop_ghost_freezes_entries(monkeypatch, tmp_path):
    """S3-1: 세션 중 broker 에 미추적 주문(유령) 관측 → 신규 진입 freeze."""
    state = UsOrderRunnerState(path=tmp_path / "s.json")
    osm = UsOrderStateMachine()
    _patch(monkeypatch, fills=(),
           open_orders=(UsOpenOrder("X9", "", "TSLA", "02", 5, 0, 5, "", "NASD"),),  # 미추적
           quotes={})
    report = us_order_tick(osm, state, _ledger(tmp_path), ChurnGuard(), _clients(),
                           UsTradingCalendar(), _settings(tmp_path), now=_NOW, kill_active=False)
    assert report["reconcile"]["ghosts"] == ["X9"]
    assert report["entry"].get("gated") is True
    assert report["entry"]["reason"] == "in_loop_ghost"


# ── 실 저장소 격리(오염 회귀 락) ─────────────────────────────────────────────────


def test_tick_journal_lands_in_injected_ledger_dir_not_real_repo(monkeypatch, tmp_path):
    """틱 원장이 주입 tmp 루트에만 쓰이고 실 저장소 ``data/us/ledger/live`` 는 무접촉.

    회귀 락: ``_settings`` 에서 ``US_DATA_LEDGER_DIR`` 이 빠지면 ``_journal_emit`` 이 실 저장소로
    폴백해 합성 체결이 누적된다(실사고 — 188행/91KB). 여기서는 ①tmp 파티션에 실제 이벤트가
    쓰였는지 ②실 파티션 디렉토리 목록이 무변동인지 둘 다 본다."""
    real_live = Path("data/us/ledger/live")
    before = sorted(p.name for p in real_live.iterdir()) if real_live.is_dir() else []

    state = UsOrderRunnerState(path=tmp_path / "s.json")
    state.working_orders["B1"] = _buy_wo()
    osm = UsOrderStateMachine()
    _ack_order(osm, "B1", "AAPL", 10)
    _patch(monkeypatch,
           fills=(UsFill("B1", "AAPL", 10, 99.5, "02", "체결", ""),),
           open_orders=(), quotes={"AAPL": 100.0})
    us_order_tick(osm, state, _ledger(tmp_path), ChurnGuard(), _clients(), UsTradingCalendar(),
                  _settings(tmp_path), now=_NOW, kill_active=False)

    journal = _live_journal_path(tmp_path)
    assert journal.is_file(), "틱이 주입 tmp 원장에 쓰지 않았다(경로 계약 변경?)"
    assert '"AAPL"' in journal.read_text(encoding="utf-8")
    after = sorted(p.name for p in real_live.iterdir()) if real_live.is_dir() else []
    assert after == before, f"실 저장소 live 파티션이 바뀌었다: {before} → {after}"


def test_real_us_ledger_write_is_tripwired():
    """conftest tripwire 자체 검증 — 실 ``data/us/`` 로의 durable write 시도는 즉시 실패한다.

    가드가 조용히 사라지면(패치 유실·경로 리터럴 변경) 이 테스트가 통과해버리므로, 실패
    자체를 단언한다. 가드는 write 전에 거부하므로 probe 파일은 생성되지 않는다."""
    from stockbot.shared.utils.atomic_json import append_jsonl, write_json

    probe_json = Path("data/us/state/__tripwire_probe.json")
    probe_jsonl = Path("data/us/ledger/live/__tripwire_probe.jsonl")
    with pytest.raises(pytest.fail.Exception, match="REAL"):
        write_json(probe_json, {"probe": 1})
    with pytest.raises(pytest.fail.Exception, match="REAL"):
        append_jsonl(probe_jsonl, {"probe": 1})
    assert not probe_json.exists()
    assert not probe_jsonl.exists()

    # S3-6(safety-auditor 2026-08-23): US 4계층 전부가 가드 대상이다 — 후보/스캔 산출(observe)과
    # 측정·cohort(learning)도 같은 상대 기본값 폴백을 갖고, 오염되면 거짓 후보·거짓 성과가 된다.
    for probe in (
        Path("data/us/observe/candidates/__tripwire_probe.json"),
        Path("data/us/learning/__tripwire_probe.json"),
    ):
        with pytest.raises(pytest.fail.Exception, match="REAL"):
            write_json(probe, {"probe": 1})
        assert not probe.exists()
