"""Tests for S6 exit + synthetic protection (Phase 5D-2b-3, S6).

S4b dry-ran the synthetic stop (computed would_exit, submitted nothing). S6 wires the real
protective exit:

  * a FULL_EXIT (stop hit) submits ONE market SELL via the gated client (deferred-fill: the
    position closes only when reconcile observes the balance reduction — _apply_exit_fills);
  * a stale FILLED BUY must NOT resurrect a position the exit already popped (ledger guard);
  * held BOT shares with no synthetic stop are detected (CRITICAL alert + block; no auto-flatten);
  * daily P&L is marked to market (realized + unrealized) for the entry RiskEngine + a loss alert.

PARTIAL_EXIT (TP1/TP2 profit-taking) IS executed (S6b): the partial SELL submits and the stop/
state advance in place at submit, the fill reduces the position. Live data stays structural-0
(NullIndicatorFeed never activates -> no entry -> no position -> no exit); these tests SEED
positions / orders directly to exercise the paths live data never reaches.
"""
from __future__ import annotations

import dataclasses as _dc
import json
from datetime import UTC, datetime, timedelta

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    _NAKED_REALERT_TICKS,
    LoopLedger,
    StaleProtectionParams,
    _apply_exit_fills,
    _build_position_on_fill,
    _detect_naked,
    _stale_protection,
    build_order_runtime,
    order_tick,
)
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.execution.order_reconciler import MismatchCause, ReconcileOutcome
from stockbot.execution.order_state_machine import OrderState
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.learning.trade_journal_sink import TradeJournalSink
from stockbot.position.models import ManageParams, Position, PositionAction, PositionState
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from stockbot.shared.kis.order_records import Holding
from stockbot.shared.utils.env_loader import Settings
from tests.unit import _live_keys as _lk  # 복합키(symbol x strategy_id) resolver — slice A

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"
SYM = "005930"

# 2026-05-29 is a Friday; 14:00 KST = 05:00 UTC -> inside the continuous session.
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
# 2026-05-30 is a Saturday -> outside any session (used for EXIT-always-allowed).
_SAT_MIDDAY = datetime(2026, 5, 30, 5, 0, tzinfo=UTC)

_ACK = {
    "rt_cd": "0", "msg_cd": "APBK0013",
    "output": {"ODNO": "0000117057", "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"},
}
_REJECT = {"rt_cd": "1", "msg_cd": "40610000", "msg1": "주문이 거부되었습니다"}


def _price_body(price: float) -> dict:
    return {
        "rt_cd": "0",
        "output": {
            "stck_prpr": str(int(price)),
            "wghn_avrg_stck_prc": str(int(price)),
            "stck_hgpr": str(int(price + 1000)),
            "stck_lwpr": str(int(price - 1000)),
            "acml_vol": "1000000",
        },
    }


def _balance_row(symbol: str, qty: int, avg: float = 70000.0) -> dict[str, str]:
    return {
        "pdno": symbol, "hldg_qty": str(qty),
        "pchs_avg_pric": str(int(avg)), "prpr": str(int(avg)), "ord_psbl_qty": str(qty),
    }


def _settings(tmp_path, *, enable_trading: str = "true") -> Settings:
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL,  # S4 E2: LIVE-only order runtime
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
            "ENABLE_TRADING": enable_trading,
            "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
            # M-4 mechanics: conviction 게이트 OFF(불타기 집행 경로 검증 — 게이트는 test_s0d_m4 커버).
            "PYRAMID_CONVICTION_GATED": "false",
        },
        "test",
    )


def _ack_with_odno(seq: int) -> dict:
    """A clean order-cash ack with a UNIQUE ODNO (KIS issues one per order). seq 0 == _ACK."""
    return {
        "rt_cd": "0", "msg_cd": "APBK0013",
        "output": {"ODNO": f"{117057 + seq:010d}", "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"},
    }


def _router(
    *, holdings_box, price_box, order_response=None, equity=None, equity_box=None
) -> httpx.MockTransport:
    """holdings_box / price_box are mutable {"rows": [...]} / {"price": float|None} so a tick can
    change the balance (simulate a fill) or the price between calls. order_response overrides the
    order-cash body (default: a clean ack with a unique ODNO per order). equity (if set) populates
    output2.tot_evlu_amt (the live account equity); equity_box (mutable {"equity": float|None})
    overrides it per-call so the sourced equity can VARY between ticks (R3-s2 L1 anchor test)."""
    order_seq = [0]

    def _output2() -> list[dict[str, str]]:
        eq = equity_box["equity"] if equity_box is not None else equity
        return [{"tot_evlu_amt": str(int(eq)), "dnca_tot_amt": str(int(eq))}] if eq else []

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        price = price_box["price"]
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(
                200,
                json={"rt_cd": "0", "output1": list(holdings_box["rows"]), "output2": _output2()},
            )
        if "inquire-daily-ccld" in path:
            row = next((r for r in holdings_box["rows"] if r["pdno"] == SYM), None)
            held = int(row["hldg_qty"]) if row is not None else 0
            filled = max(0, min(50, held - 100))
            avg_fill = 0.0
            if filled and row is not None:
                avg_fill = (float(row["pchs_avg_pric"]) * held - 70000.0 * 100) / filled
            odno = request.url.params.get("ODNO", "0000117057")
            return httpx.Response(200, json={"rt_cd": "0", "output1": [{
                "odno": odno, "ord_qty": "50", "tot_ccld_qty": str(filled),
                "rmn_qty": str(50 - filled), "avg_prvs": str(avg_fill), "cncl_yn": "N",
            }], "output2": {}})
        if "inquire-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output": {}})
            return httpx.Response(200, json=_price_body(price))
        if "inquire-asking-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output1": {}})
            return httpx.Response(
                200,
                json={"rt_cd": "0",
                      "output1": {"bidp1": str(int(price - 50)), "askp1": str(int(price + 50))}},
            )
        if "order-cash" in path:
            if order_response is not None:
                return httpx.Response(200, json=order_response)
            ack = _ack_with_odno(order_seq[0])
            order_seq[0] += 1
            return httpx.Response(200, json=ack)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _rt(tmp_path, *, rows=(), price=None, order_response=None, equity=None, equity_box=None):
    holdings_box = {"rows": list(rows)}
    price_box = {"price": price}
    http = httpx.Client(
        transport=_router(
            holdings_box=holdings_box, price_box=price_box,
            order_response=order_response, equity=equity, equity_box=equity_box,
        )
    )
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    return runtime, build_order_runtime(runtime, manage_params=ManageParams(pyramid_conviction_gated=False)), holdings_box, price_box


def _position(
    symbol=SYM, qty=10, *, entry=70000.0, stop=69000.0,
    current_stop=None, high=None, state=PositionState.INITIAL_RISK,
) -> Position:
    return Position(
        run_id="paper-20260530T0600Z-ab12", symbol=symbol, entry_price=entry,
        initial_stop=stop, per_share_risk=entry - stop, qty_initial=qty, qty_open=qty,
        current_stop=current_stop if current_stop is not None else stop,
        high_water_price=high if high is not None else entry, state=state,
    )


def _decision(run_id: str, symbol=SYM, *, entry=70000.0, stop=69000.0) -> EntryDecision:
    return EntryDecision(
        schema_version=SCHEMA_VERSION, run_id=run_id,
        decided_at_utc="2026-05-29T05:00:00+00:00", trading_date="2026-05-29",
        symbol=symbol, action=EntryAction.ENTER_NOW, reason="full_size",
        qty=10, entry_price=entry, stop_loss=stop, limit_price=None,
        per_share_risk=entry - stop, risk_amount_krw=(entry - stop) * 10,
        risk_score=10.0, rr_checked=False, hard_block=None,
    )


# --------------------------- FULL_EXIT submission (deferred) ---------------------------


def test_full_exit_submits_deferred_sell(tmp_path):
    """price <= stop -> FULL_EXIT submits ONE market SELL; the position is NOT mutated (the close
    is deferred to the fill via reconcile). The OSM carries a working SELL acked with the ODNO."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    pos = _position()
    managed = {SYM: pos}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    assert report.exits_submitted == 1
    sub = report.exit_submissions[SYM]
    assert sub.submitted is True and sub.action == "full_exit" and sub.qty == 10
    assert sub.broker_order_no == "0000117057"
    assert _lk.get(managed, SYM) is pos  # deferred: not mutated, still managed
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1 and sells[0].state is OrderState.ACKNOWLEDGED


def test_full_exit_is_not_gated_by_kill_or_session(tmp_path):
    """EXIT-always-allowed: a stop fires even with the kill switch active AND outside the session.
    A synthetic stop the loop refused to fire (because the market is closed) is MORE dangerous."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    managed = {SYM: _position()}
    report = order_tick(
        runtime, rt, managed, kill_switch_active=True, now=_SAT_MIDDAY
    )
    assert report.session_open is False
    assert report.exits_submitted == 1  # exit fired regardless of kill + closed session


def test_full_exit_not_frozen_by_equity_stale_gate(tmp_path):
    """EXIT-always-allowed under the EQUITY_SOURCE_STALE entry PAUSE (이 슬라이스의 가장 안전-critical
    불변식). equity-stale 가드는 신규 진입만 막고(분모 신뢰불가) 보호 청산은 절대 얼리지 않는다 — 떨어지는
    가격에 스톱이 얼면 naked 손실. 게이트 ARMED: equity=None(output2 summary 없음→live_equity=None) +
    양수 account_equity → equity_stale=True. 발화하는 스톱(price 68000 <= stop)은 그래도 SELL을 제출한다.
    equity_source_stale은 entry RiskEngine에만 흐르고 manage/exit 경로엔 안 들어간다(구조적 분리)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)  # equity=None
    managed = {SYM: _position()}
    report = order_tick(runtime, rt, managed, account_equity=10_000_000.0, now=_FRI_MIDDAY)
    assert report.equity_source_stale is True   # 게이트 armed(신규 진입이면 차단됐을 상태)
    assert report.exits_submitted == 1          # 보호 SELL은 얼지 않음(발화)
    assert report.exit_submissions[SYM].submitted is True
    assert report.exit_submissions[SYM].action == "full_exit"


def test_full_exit_not_frozen_by_trading_disarm(tmp_path):
    """B-1-4 trading arm은 신규 진입만 막고 보호 청산은 절대 얼리지 않는다(trading_disarmed는 section H
    entry loop의 skip_submit에만 작용, 청산은 section F에서 이미 실행). 발화하는 스톱은 disarmed여도 SELL."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    managed = {SYM: _position()}
    report = order_tick(runtime, rt, managed, trading_disarmed=True, now=_FRI_MIDDAY)
    assert report.trading_disarmed is True
    assert report.exits_submitted == 1          # 보호 SELL은 얼지 않음
    assert report.exit_submissions[SYM].action == "full_exit"


def test_full_exit_submit_failure_marks_unknown(tmp_path):
    """submit_sell raising (broker reject) does NOT prove the position is gone OR still held: the
    OSM SELL goes UNKNOWN (BLOCKING), an alert fires, the position is retained, reconcile owns it."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0, order_response=_REJECT
    )
    alerts: list[str] = []
    ledger = LoopLedger()
    managed = {SYM: _position()}
    r1 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)

    assert r1.exits_submitted == 0
    assert r1.exit_submissions[SYM].action == "submit_error"
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1 and sells[0].state is OrderState.UNKNOWN
    assert _lk.has(managed, SYM)  # never assumed flat
    assert any("UNKNOWN" in a for a in alerts)
    # the UNKNOWN order blocks new entries from the NEXT tick (it is set during F, after the
    # blocked set is computed); the working-order guard also prevents a duplicate exit submit.
    r2 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    assert SYM in r2.blocked_symbols
    assert r2.exit_submissions[SYM].action == "skip_working"


def test_partial_exit_submits_sell_and_advances_stop_state(tmp_path):
    """S6b: TP1 hit -> PARTIAL_EXIT submits ONE market SELL for the partial exit_qty AND advances
    the stop (breakeven) + state (TP1_LOCKED) IN PLACE on a CONFIRMED submit; the qty reduction is
    deferred to the fill. (The stop-raise + state advance are atomic with a SELL that actually
    landed — a failed submit must NOT retire the rung; see the submit-failure test below.)"""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=71000.0)
    pos = _position()  # entry 70000, R 1000 -> tp1 71000, tp1_fraction 0.4 -> exit_qty 4
    managed = {SYM: pos}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    ev = report.manage_evals[SYM]
    assert ev.action == PositionAction.PARTIAL_EXIT.value and ev.would_exit is True
    assert report.exits_submitted == 1
    assert report.exit_submissions[SYM].action == "partial_exit"
    assert report.exit_submissions[SYM].qty == 4               # the partial exit_qty, not the full 10
    assert _lk.get(managed, SYM).current_stop == 70000.0                # stop raised to breakeven IN PLACE
    assert _lk.get(managed, SYM).state == PositionState.TP1_LOCKED      # state advanced IN PLACE
    assert _lk.get(managed, SYM).qty_open == 10                         # qty reduction DEFERRED to the fill


def test_partial_exit_submit_failure_does_not_consume_tp_rung(tmp_path):
    """Codex/deep-review: a TP1 PARTIAL_EXIT whose SELL submit RAISES (broker reject -> OSM SELL
    UNKNOWN, action='submit_error') must NOT advance the rung. The stop-raise + state advance are
    ONE atomic transition with the partial sale; applying them when ZERO shares were sold would mark
    TP1 done forever (manage() only re-asks TP1 from INITIAL_RISK) and silently desync the scale-out
    ladder from reality until an operator triages the UNKNOWN. The RUNG (state + stop) must stay at
    INITIAL_RISK / the ORIGINAL (wider) stop so it re-fires once the UNKNOWN is resolved (operator-
    driven), while the original stop protects meanwhile (never naked). high_water, being a pure
    observation, still advances (Codex MAJOR). Contrast the success path above (submitted=True ->
    advances the rung) and FULL_EXIT (never mutates before submit)."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71000.0, order_response=_REJECT
    )
    alerts: list[str] = []
    pos = _position()  # entry 70000, R 1000 -> TP1 at 71000, tp1_fraction 0.4 -> exit_qty 4
    managed = {SYM: pos}
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    ev = report.manage_evals[SYM]
    assert ev.action == PositionAction.PARTIAL_EXIT.value and ev.would_exit is True  # TP1 DID fire
    assert report.exits_submitted == 0                          # but nothing landed
    sub = report.exit_submissions[SYM]
    assert sub.submitted is False and sub.action == "submit_error"
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1 and sells[0].state is OrderState.UNKNOWN
    # THE FIX: the RUNG is NOT consumed — state stays INITIAL_RISK and the stop stays at the original
    # (wider) level, so the next tick re-asks TP1 once the UNKNOWN clears instead of skipping to TP2
    # forever. (qty_open unchanged — the reduction is deferred to a fill that never comes.)
    assert _lk.get(managed, SYM).state == PositionState.INITIAL_RISK
    assert _lk.get(managed, SYM).current_stop == 69000.0                 # NOT raised to breakeven (no sale)
    assert _lk.get(managed, SYM).qty_open == 10
    # but high_water IS advanced (Codex MAJOR): a pure max-price observation independent of the
    # failed sale, so a later trail is computed from the true MFE (71000), not a stale low (70000).
    assert _lk.get(managed, SYM).high_water_price == 71000.0
    assert any("UNKNOWN" in a for a in alerts)


# --------------------------- deferred SELL fill application (D'') ---------------------------


def test_deferred_sell_fill_closes_and_realizes(tmp_path):
    """Two ticks: tick 1 submits the SELL; tick 2 the balance has dropped -> reconcile records the
    fill -> the position is popped and the loss realized into the ledger ((68000-70000)*10)."""
    runtime, rt, hbox, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    ledger = LoopLedger()
    managed = {SYM: _position()}

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # tick 1: SELL submitted
    assert _lk.has(managed, SYM)

    hbox["rows"] = []  # the SELL filled -> balance flat on the next poll
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # tick 2: applied

    assert not _lk.has(managed, SYM)  # closed
    assert len(report.exit_fills) == 1
    fr = report.exit_fills[0]
    assert fr.closed is True and fr.filled_qty == 10 and fr.fill_price == 68000.0
    # R3-s2 L2: realized is now booked NET of KR costs (commission both sides + 증권거래세) via the
    # cost_model SSOT. gross (68000-70000)*10 = -20000; net = -20000 - 207(comm) - 1360(STT) = -21567.
    assert fr.realized_krw == pytest.approx(-21567.0)
    assert report.mtm_realized_krw == pytest.approx(-21567.0)


def test_pyramid_add_submits_buy_then_grows_on_balance_fill(tmp_path):
    """M-4 live: manage ADD submits once; ACK leaves the Position unchanged and the next broker
    balance delta applies the fill-derived grow. EXIT SELL remains zero."""
    # TP1_LOCKED, current_stop 69000(미상향), high_water 70500, price 71500 = new high, MFE 2.5R
    # (>= arm 1.0), below TP2 72000 -> manage() returns ADD. qty 100 -> add 50.
    runtime, rt, holdings_box, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 100)], price=71500.0
    )
    pos = _position(
        qty=100, current_stop=69000.0, high=70500.0, state=PositionState.TP1_LOCKED,
    )
    managed = {SYM: pos}
    ledger = LoopLedger()
    report = order_tick(
        runtime, rt, managed, account_equity=100_000_000.0, now=_FRI_MIDDAY, ledger=ledger
    )

    ev = report.manage_evals[SYM]
    assert ev.action == PositionAction.ADD.value and ev.would_exit is False
    assert report.exits_submitted == 0                  # no SELL
    assert report.adds_submitted == 1                   # ONE add BUY submitted
    assert report.pyramid_add_submissions[SYM].submitted is True
    assert _lk.get(managed, SYM).qty_open == 100
    assert SYM in ledger.pyramid_add_markers
    holdings_box["rows"] = [_balance_row(SYM, 150, avg=70500.0)]
    order_tick(
        runtime, rt, managed, account_equity=100_000_000.0, now=_FRI_MIDDAY, ledger=ledger
    )
    grown = _lk.get(managed, SYM)
    assert grown.qty_open == 150 and grown.pyramid_count == 1
    assert grown.current_stop > 69000.0                  # total-1R stop RAISED
    # the add BUY is NOT in the OSM (reconciler trap avoidance)
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]


def test_partial_sell_fill_reduces_and_keeps_managing(tmp_path):
    """A FULL_EXIT SELL that only PARTIALLY fills reduces qty_open and keeps the remainder managed
    (synthetic stop still active); realized is booked only on completion."""
    runtime, rt, hbox, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    ledger = LoopLedger()
    managed = {SYM: _position(qty=10)}

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # SELL qty 10 submitted
    hbox["rows"] = [_balance_row(SYM, 4)]  # only 6 of 10 sold so far
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)

    assert _lk.has(managed, SYM)  # still managed
    assert _lk.get(managed, SYM).qty_open == 4  # reduced to the unsold remainder
    fr = report.exit_fills[0]
    assert fr.closed is False and fr.new_qty_open == 4 and fr.realized_krw == 0.0


def test_working_sell_guard_blocks_double_exit(tmp_path):
    """While a SELL is working and the stop is still hit, the next tick does NOT submit a second
    SELL — exactly one protective order per symbol."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    ledger = LoopLedger()
    managed = {SYM: _position()}

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # SELL submitted
    # balance unchanged (fill not yet observed) -> SELL still working, stop still hit
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)

    assert report.exits_submitted == 0
    assert report.exit_submissions[SYM].action == "skip_working"
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1  # still just the one


def test_exit_unpriced_diverges_not_fabricated(tmp_path):
    """A reduction observed with NO usable price (transient quote gap on the SELL's symbol) must
    diverge PRICE_UNAVAILABLE (fail-closed), never fabricate a sell price (CRITICAL #2)."""
    runtime, rt, hbox, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    ledger = LoopLedger()
    managed = {SYM: _position()}

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # SELL submitted
    hbox["rows"] = []          # the SELL filled (balance dropped) ...
    pbox["price"] = None       # ... but the quote is unavailable this tick
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)

    sell = next(o for o in rt.observe.osm.all_orders() if o.side is Side.SELL)
    finding = next(f for f in report.reconcile_findings if f.order_id == sell.order_id)
    assert finding.outcome is ReconcileOutcome.DIVERGED
    assert finding.cause is MismatchCause.PRICE_UNAVAILABLE
    assert _lk.has(managed, SYM)  # not closed on an unpriced fill
    assert SYM in report.blocked_symbols


# --------------------------- resurrection guard (D') ---------------------------


def test_built_position_not_resurrected_after_pop(tmp_path):
    """Once a BUY fill builds a Position and an exit pops it, the stale FILLED BUY (which lives in
    all_orders forever) must NOT rebuild the closed position — the ledger guard makes a BUY fill
    processed exactly once."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70000.0)
    rt.observe.osm.register(
        order_id="buy-1", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-1")
    rt.observe.osm.acknowledge("buy-1")
    rt.observe.osm.record_fill("buy-1", fill_qty=10, fill_price=70000.0)
    rt.sidecar.register_intent(
        order_id="buy-1", symbol=SYM, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00", decision=_decision(runtime.run_id),
    )
    ledger = LoopLedger()
    managed: dict[str, Position] = {}

    _build_position_on_fill(rt, managed, ledger, alert=None)
    assert _lk.has(managed, SYM)  # built once

    managed.pop(SYM)  # an exit pops it
    _build_position_on_fill(rt, managed, ledger, alert=None)
    assert not _lk.has(managed, SYM)  # NOT resurrected from the stale FILLED BUY


# --------------------------- naked detection ---------------------------


def test_naked_inventory_from_build_reject_is_blocked(tmp_path):
    """A filled BUY whose Position build is rejected (W2: filled below stop) leaves held bot shares
    with no managed Position -> naked: CRITICAL alert + the symbol blocked from new entries. NOT
    auto-flattened."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10, avg=68000.0)], price=68000.0)
    rt.observe.osm.register(
        order_id="buy-1", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-1")
    rt.observe.osm.acknowledge("buy-1")
    rt.observe.osm.record_fill("buy-1", fill_qty=10, fill_price=68000.0)  # below stop 69000 -> W2
    rt.sidecar.register_intent(
        order_id="buy-1", symbol=SYM, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00",
        decision=_decision(runtime.run_id, entry=70000.0, stop=69000.0),
    )
    alerts: list[str] = []
    managed: dict[str, Position] = {}
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    assert not _lk.has(managed, SYM)
    assert [r.symbol for r in report.naked_findings] == [SYM]
    assert SYM in report.blocked_symbols
    assert any("NAKED" in a for a in alerts)


def test_external_holding_is_never_naked(tmp_path):
    """A held symbol with NO bot order is external (the bot never opened it) — never naked, never
    flagged, never the bot's to flatten (the 빙그레 case)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row("005180", 1)], price=70000.0)
    managed: dict[str, Position] = {}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    assert report.naked_findings == ()
    assert "005180" in report.ownership.external_symbols


def test_naked_alert_not_spammed_within_cadence_window(tmp_path):
    """The naked CRITICAL alert does NOT fire every tick — within the _NAKED_REALERT_TICKS window
    it fires only on the first naked tick (the report still surfaces it every tick). Re-alert on the
    cadence boundary is covered by test_naked_alert_refires_on_cadence_and_resets."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10, avg=68000.0)], price=68000.0)
    rt.observe.osm.register(
        order_id="buy-1", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-1")
    rt.observe.osm.acknowledge("buy-1")
    rt.observe.osm.record_fill("buy-1", fill_qty=10, fill_price=68000.0)
    rt.sidecar.register_intent(
        order_id="buy-1", symbol=SYM, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00",
        decision=_decision(runtime.run_id, entry=70000.0, stop=69000.0),
    )
    alerts: list[str] = []
    ledger = LoopLedger()
    managed: dict[str, Position] = {}
    r1 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    r2 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)

    naked_alerts = [a for a in alerts if "NAKED" in a]
    assert len(naked_alerts) == 1  # only the first naked tick alerts within the cadence window
    assert r1.naked_findings and r2.naked_findings  # but surfaced every tick in the report


def test_naked_alert_refires_on_cadence_and_resets():
    """Fix C: a STANDING naked position re-alerts on a cadence (first tick + every
    _NAKED_REALERT_TICKS) so a missed one-shot alert cannot leave it silently unprotected; the
    per-symbol counter resets the moment the gap is resolved (a re-occurrence alerts immediately)."""
    holding = (Holding(symbol=SYM, qty=10, avg_price=70000.0, current_price=70000.0),)
    ledger = LoopLedger()
    alerts: list[str] = []

    def naked_tick(holdings):
        return _detect_naked(
            holdings, frozenset(), {}, frozenset(), frozenset(), ledger, alert=alerts.append
        )

    for _ in range(_NAKED_REALERT_TICKS):
        naked_tick(holding)
    # alert on tick 1 (n==1) and tick _NAKED_REALERT_TICKS (n % cadence == 0)
    assert len(alerts) == 2
    assert ledger.naked_ticks[SYM] == _NAKED_REALERT_TICKS

    naked_tick(())                       # recovered (no longer held) -> counter pruned
    assert SYM not in ledger.naked_ticks
    naked_tick(holding)                  # re-occurrence alerts immediately again
    assert len(alerts) == 3


# --------------------------- Fix A/B: mix between holding and position ---------------------------


def test_full_exit_pops_even_when_holding_exceeds_position(tmp_path):
    """Fix B: when the holding exceeds the managed position qty (mix — e.g. an operator manually
    bought more of a managed symbol), a FULL_EXIT sells the POSITION qty and the position MUST pop.
    Keying the post-fill size off the holding baseline (old bug) left a phantom remainder managed
    (fail-open); keyed off position_qty_at_submit it pops, and the leftover holding surfaces as
    naked (fail-loud) rather than being silently kept."""
    runtime, rt, hbox, _ = _rt(tmp_path, rows=[_balance_row(SYM, 12)], price=68000.0)
    ledger = LoopLedger()
    managed = {SYM: _position(qty=10)}  # position 10, but the balance holds 12

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # SELL qty 10 submitted
    hbox["rows"] = [_balance_row(SYM, 2)]  # the 10-share SELL filled -> 2 residual shares remain
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)

    assert not _lk.has(managed, SYM)  # POPPED — not a phantom 2-share remainder
    fr = report.exit_fills[0]
    assert fr.closed is True and fr.filled_qty == 10
    naked = [r for r in report.naked_findings if r.symbol == SYM]
    assert naked and naked[0].qty == 2  # leftover holding surfaces as naked (fail-loud)
    assert SYM in report.blocked_symbols


def test_partial_entry_fill_builds_protected_position(tmp_path):
    """C3 S6b: a market entry BUY that only PARTIALLY fills now BUILDS a managed Position on its
    first filled share (synthetic stop armed immediately) — it is NOT naked. The earlier Fix-A
    behavior (partial = naked) is superseded: the partial shares now carry a stop."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 4)], price=70000.0)
    rt.observe.osm.register(
        order_id="buy-1", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-1")
    rt.observe.osm.acknowledge("buy-1")
    rt.observe.osm.record_fill("buy-1", fill_qty=4, fill_price=70000.0)  # 4 of 10 -> PARTIALLY_FILLED
    rt.sidecar.register_intent(
        order_id="buy-1", symbol=SYM, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00", decision=_decision(runtime.run_id),
    )
    alerts: list[str] = []
    managed: dict[str, Position] = {}
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    assert _lk.has(managed, SYM)  # BUILT on the partial fill
    assert _lk.get(managed, SYM).qty_open == 4  # tracks the cumulative fill
    assert _lk.get(managed, SYM).current_stop == 69000.0  # synthetic stop armed
    fr = [r for r in report.fill_rows if r.symbol == SYM]
    assert fr and fr[0].built is True and fr[0].qty == 4 and fr[0].grown is False
    assert not [r for r in report.naked_findings if r.symbol == SYM]  # protected -> not naked


def _register_partial_buy(rt, run_id, *, order_qty=10, fill_qty=4, fill_price=70000.0):
    """Seed a PARTIALLY_FILLED entry BUY (cum=fill_qty < order_qty) with its sidecar decision."""
    rt.observe.osm.register(
        order_id="buy-1", run_id=run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=order_qty,
    )
    rt.observe.osm.submit("buy-1")
    rt.observe.osm.acknowledge("buy-1")
    rt.observe.osm.record_fill("buy-1", fill_qty=fill_qty, fill_price=fill_price)
    rt.sidecar.register_intent(
        order_id="buy-1", symbol=SYM, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00", decision=_decision(run_id),
    )


def test_grow_rebuilds_vwap_entry(tmp_path):
    """C3 S6b grow: a later partial on the SAME order folds into the Position — qty_open tracks the
    cumulative fill and entry_price is re-derived to the OSM VWAP. The stop is NEVER lowered."""
    runtime, rt, _, _ = _rt(tmp_path)
    _register_partial_buy(rt, runtime.run_id, fill_qty=4, fill_price=70000.0)
    managed: dict[str, Position] = {}
    ledger = LoopLedger()

    _build_position_on_fill(rt, managed, ledger)
    assert _lk.get(managed, SYM).qty_open == 4 and _lk.get(managed, SYM).entry_price == 70000.0

    # remainder fills at a higher price -> cum 10 (FILLED), VWAP = (4*70000 + 6*71000)/10 = 70600
    rt.observe.osm.record_fill("buy-1", fill_qty=6, fill_price=71000.0)
    rows = _build_position_on_fill(rt, managed, ledger)
    assert _lk.get(managed, SYM).qty_open == 10  # grown to the full cumulative fill
    assert _lk.get(managed, SYM).entry_price == 70600.0  # VWAP re-derived (honest cost basis)
    assert _lk.get(managed, SYM).per_share_risk == 70600.0 - 69000.0
    assert _lk.get(managed, SYM).current_stop == 69000.0  # stop unchanged (raise-only)
    assert any(r.grown and r.qty == 10 for r in rows)
    assert "buy-1" in ledger.built_order_ids  # FILLED -> finalized (no further grow / no resurrection)


def test_grow_freezes_entry_when_vwap_drops_to_stop(tmp_path):
    """C3 S6b grow W2 fallback: if a later fill drags the VWAP to/below the stop, a VWAP rebuild
    would be born past its own stop (invalid). The fallback grows the QUANTITY only and FREEZES the
    original entry/R/stop — the position stays sound + managed, never un-managed (it will flatten
    once the BUY is terminal since it is stop-breached)."""
    runtime, rt, _, _ = _rt(tmp_path)
    _register_partial_buy(rt, runtime.run_id, fill_qty=4, fill_price=70000.0)
    managed: dict[str, Position] = {}
    ledger = LoopLedger()
    _build_position_on_fill(rt, managed, ledger)

    # remainder fills FAR below -> VWAP = (4*70000 + 6*60000)/10 = 64000 < stop 69000 -> freeze
    rt.observe.osm.record_fill("buy-1", fill_qty=6, fill_price=60000.0)
    rows = _build_position_on_fill(rt, managed, ledger)
    assert _lk.get(managed, SYM).qty_open == 10  # qty grew
    assert _lk.get(managed, SYM).entry_price == 70000.0  # entry FROZEN (no invalid VWAP rebuild)
    assert _lk.get(managed, SYM).current_stop == 69000.0  # stop intact
    assert any(r.grown and "freeze" in r.detail for r in rows)


def test_no_resurrection_after_terminal_pop(tmp_path):
    """C3 S6b resurrection guard: once a BUY is TERMINAL its build/grow is finalized into
    built_order_ids. If a later exit POPS the symbol, the now-stale FILLED BUY must NOT rebuild it."""
    runtime, rt, _, _ = _rt(tmp_path)
    _register_partial_buy(rt, runtime.run_id, fill_qty=10, fill_price=70000.0)  # FILLED in one go
    managed: dict[str, Position] = {}
    ledger = LoopLedger()
    _build_position_on_fill(rt, managed, ledger)
    assert _lk.has(managed, SYM) and "buy-1" in ledger.built_order_ids

    managed.pop(SYM)  # simulate an exit popping the position
    rows = _build_position_on_fill(rt, managed, ledger)
    assert not _lk.has(managed, SYM)  # NOT resurrected from the stale FILLED BUY
    assert not rows


def test_partial_entry_exit_deferred_then_fires_after_terminal(tmp_path):
    """C3 S6b exit gate (Codex CRITICAL 1/3): a stop that fires while the entry BUY is STILL working
    must NOT submit a SELL (a SELL coexisting with a growing BUY breaks paper-view fill accounting and
    could pop a position mid-grow). It is DEFERRED + cadence-alerted, and fires the instant the BUY
    goes terminal."""
    runtime, rt, hbox, _pbox = _rt(tmp_path, rows=[_balance_row(SYM, 4)], price=68000.0)  # below stop
    _register_partial_buy(rt, runtime.run_id, fill_qty=4, fill_price=70000.0)
    alerts: list[str] = []
    managed: dict[str, Position] = {}
    ledger = LoopLedger()

    # tick 1: built on the partial, price below stop -> FULL_EXIT wanted but DEFERRED (BUY working)
    r1 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    assert _lk.has(managed, SYM)
    assert r1.exits_submitted == 0
    assert r1.exit_submissions[SYM].action == "defer_working_buy"
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert any("DEFERRED" in a for a in alerts)
    assert ledger.exit_deferred_ticks[SYM] == 1

    # tick 2: the BUY fully fills (balance -> 10) -> reconcile FILLED -> grow + finalize; the working
    # -BUY gate clears so the deferred FULL_EXIT now submits its SELL.
    hbox["rows"] = [_balance_row(SYM, 10)]
    r2 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    assert r2.exits_submitted == 1
    assert r2.exit_submissions[SYM].action == "full_exit"
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1 and sells[0].state is OrderState.ACKNOWLEDGED
    assert SYM not in ledger.exit_deferred_ticks  # deferral cleared


def test_managed_excess_surfaces_naked():
    """C3 S6b: a managed symbol whose HOLDING exceeds its Position qty_open with NO working order
    (a partial remainder that filled after a restart — fresh OSM cannot grow the re-adopted Position)
    surfaces the SURPLUS as naked (loud), instead of the qty-blind `symbol in managed` skip silently
    hiding it. A working order excuses a transient divergence."""
    managed = {SYM: _position(qty=4)}  # Position covers 4
    holding = (Holding(symbol=SYM, qty=10, avg_price=70000.0, current_price=70000.0),)  # 10 held
    alerts: list[str] = []
    rows = _detect_naked(
        holding, frozenset(), managed, frozenset(), frozenset(), LoopLedger(), alert=alerts.append
    )
    assert rows and rows[0].symbol == SYM and rows[0].qty == 6  # the 6-share surplus is naked
    assert any("surplus" in a.lower() for a in alerts)

    # a working order (entry BUY still growing / exit SELL reducing) excuses the divergence
    rows2 = _detect_naked(
        holding, frozenset(), managed, frozenset({SYM}), frozenset(), LoopLedger()
    )
    assert not rows2


def test_unknown_buy_held_shares_surface_naked(tmp_path):
    """Codex safety CRITICAL: a BUY that went UNKNOWN (submit raised) but whose shares the broker
    actually HOLDS has NO managed Position. The 'working order -> not naked' pass must NOT excuse a
    fate-unresolved BUY — its filled shares carry no synthetic stop and ARE naked (alert + block)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 5)], price=70000.0)
    rt.observe.osm.register(
        order_id="buy-x", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-x")
    rt.observe.osm.mark_unknown("buy-x", detail="submit raised; fate unresolved")
    alerts: list[str] = []
    managed: dict[str, Position] = {}
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    assert not _lk.has(managed, SYM)  # cum 0 -> nothing built
    assert [r for r in report.naked_findings if r.symbol == SYM]  # surfaced despite the working order
    assert SYM in report.blocked_symbols


def test_managed_surplus_with_unknown_buy_surfaces_naked(tmp_path):
    """Codex safety MAJOR (residual): a managed symbol whose entry BUY went UNKNOWN, then the broker
    filled MORE so holding > qty_open. A fate-unresolved order can neither grow the Position nor
    record the fill, so a 'working order' UNKNOWN must NOT excuse the surplus — it surfaces naked."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 7)], price=70000.0)  # above stop
    managed = {SYM: _position(qty=4)}  # Position covers 4, but 7 are held
    rt.observe.osm.register(
        order_id="buy-u", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-u")
    rt.observe.osm.mark_unknown("buy-u", detail="reconcile drift")
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    naked = [r for r in report.naked_findings if r.symbol == SYM]
    assert naked and naked[0].qty == 3  # 7 held - 4 managed = 3 unprotected surplus
    assert SYM in report.blocked_symbols


def test_unknown_buy_does_not_defer_protective_exit(tmp_path):
    """Codex safety CRITICAL: an UNKNOWN BUY never self-resolves, so it must NOT count as a working
    BUY in the exit gate — otherwise a stop-breached managed position's protective SELL is deferred
    FOREVER. The gate excludes UNKNOWN: the SELL fires."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)  # below stop
    managed = {SYM: _position(qty=10)}  # a managed position (built by an earlier, now-gone order)
    # a SEPARATE BUY on the same symbol that went UNKNOWN (its fate never resolves on its own)
    rt.observe.osm.register(
        order_id="buy-unk", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=5,
    )
    rt.observe.osm.submit("buy-unk")
    rt.observe.osm.mark_unknown("buy-unk", detail="submit raised")

    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    # the UNKNOWN BUY does NOT gate the exit -> the stop-breached position's SELL is submitted
    assert report.exit_submissions[SYM].action == "full_exit"
    assert report.exits_submitted == 1


def test_stale_protection_defers_and_surfaces_for_working_buy(tmp_path):
    """Codex safety MAJOR: a danger-zone stale exit blocked by a still-working entry BUY must be
    SURFACED as a deferred exit (cadence-alertable), not lost in the generic DATA_STALE alert."""
    runtime, rt, _, _ = _rt(tmp_path)
    pos = _position(entry=70000.0, stop=60000.0)  # R = 10000
    ledger = LoopLedger()
    ledger.last_price[SYM] = 63000.0  # danger: 60000 < 63000 <= 60000 + 0.5*10000
    ledger.staleness[SYM] = 5
    ledger.blind_since[SYM] = _FRI_MIDDAY  # F-6: 에피소드 시작 시각(경과 초 판정 축)

    _eval, sub = _stale_protection(
        runtime, rt, pos, ledger, StaleProtectionParams(),
        sell_qty_at_submit=10, has_working_sell=False, has_working_buy=True,
        now=_t(90),  # elapsed 90s >= grace 60s
    )
    assert sub is not None and sub.action == "defer_working_buy"  # surfaced, not silent
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]  # no SELL placed

    # contrast: with no working BUY the same danger-zone gap DOES auto-exit
    _eval2, sub2 = _stale_protection(
        runtime, rt, pos, ledger, StaleProtectionParams(),
        sell_qty_at_submit=10, has_working_sell=False, has_working_buy=False,
        now=_t(90),
    )
    assert sub2 is not None and sub2.action == "stale_protective_exit"


# --------------------------- Fix E: UNKNOWN protective-exit escalation ---------------------------


def test_unknown_protective_sell_escalates_on_cadence(tmp_path):
    """Fix E: a protective SELL whose submit RAISED goes UNKNOWN (non-terminal) — has_working_sell
    stays True so the synthetic stop won't re-fire. It is NOT auto-resubmitted (double-sell), but a
    held position guarded only by a possibly-phantom exit must keep alerting: first tick + every
    _NAKED_REALERT_TICKS, not silently trusted."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0, order_response=_REJECT
    )
    alerts: list[str] = []
    ledger = LoopLedger()
    managed = {SYM: _position()}

    order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    esc = [a for a in alerts if "PROTECTIVE EXIT UNKNOWN" in a]
    assert len(esc) == 1  # tick 1
    # the SELL stays UNKNOWN (non-terminal); subsequent ticks within the window do NOT spam, then
    # re-alert at the cadence boundary.
    for _ in range(_NAKED_REALERT_TICKS - 1):
        order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    esc = [a for a in alerts if "PROTECTIVE EXIT UNKNOWN" in a]
    assert len(esc) == 2  # tick 1 + tick _NAKED_REALERT_TICKS


# --------------------------- Fix I: daily-loss gate INERT alert ---------------------------


def test_daily_loss_gate_inert_alerts_without_equity(tmp_path):
    """Fix I: with no live equity (account_equity <= 0) the daily-loss % cannot be computed, so the
    gate is silently OFF. When there IS an MTM loss it would otherwise catch, surface it explicitly
    instead of passing in silence."""
    # price 69500: above the stop (69000) so no exit, below entry (70000) so an unrealized loss.
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=69500.0)
    alerts: list[str] = []
    ledger = LoopLedger()
    managed = {SYM: _position()}
    report = order_tick(
        runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY,
        account_equity=0.0,
    )
    assert _lk.has(managed, SYM)  # no exit (above stop)
    assert report.mtm_unrealized_krw < 0  # there is a loss the gate cannot see
    assert any("DAILY-LOSS GATE INERT" in a for a in alerts)


def test_daily_loss_gate_not_inert_with_live_equity(tmp_path):
    """The INERT alert must NOT fire when live equity is present (the gate can be evaluated)."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=69500.0, equity=100_000_000.0
    )
    alerts: list[str] = []
    order_tick(runtime, rt, {SYM: _position()}, ledger=LoopLedger(),
               alert=alerts.append, now=_FRI_MIDDAY)
    assert not any("DAILY-LOSS GATE INERT" in a for a in alerts)


# --------------------------- R3-s2 L1: day-start daily-loss denominator anchor ---------------------------

# 2026-06-01 is a Monday; 14:00 KST = 05:00 UTC -> a NEW trading day vs _FRI_MIDDAY (2026-05-29).
_MON_MIDDAY = datetime(2026, 6, 1, 5, 0, tzinfo=UTC)


def test_daily_loss_anchor_frozen_at_day_start(tmp_path):
    """L1: the daily-loss % denominator is the day's FIRST sourced equity, frozen — a later tick whose
    SOURCED equity varies does NOT move the denominator (unifies with the shadow book's fixed base)."""
    eqbox = {"equity": 10_000_000.0}
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0, equity_box=eqbox
    )
    ledger = LoopLedger()
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}  # wide stop -> HOLD, marks unrealized
    r1 = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert ledger.session_anchor_equity_krw == pytest.approx(10_000_000.0)
    assert ledger.session_anchor_date == "2026-05-29"
    assert r1.daily_pnl_pct == pytest.approx(0.15)  # (71500-70000)*10 / 10M

    eqbox["equity"] = 5_000_000.0  # the SOURCED equity halves intraday
    r2 = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert ledger.session_anchor_equity_krw == pytest.approx(10_000_000.0)  # anchor unchanged
    assert r2.daily_pnl_pct == pytest.approx(0.15)  # STILL /10M, not /5M (which would read 0.30%)


def test_daily_loss_anchor_refreezes_on_new_trading_day(tmp_path):
    """L1: a new trading day re-freezes the anchor from that day's first sourced equity."""
    eqbox = {"equity": 10_000_000.0}
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0, equity_box=eqbox
    )
    ledger = LoopLedger()
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert ledger.session_anchor_date == "2026-05-29"
    assert ledger.session_anchor_equity_krw == pytest.approx(10_000_000.0)

    eqbox["equity"] = 20_000_000.0
    order_tick(runtime, rt, managed, ledger=ledger, now=_MON_MIDDAY)  # new day
    assert ledger.session_anchor_date == "2026-06-01"
    assert ledger.session_anchor_equity_krw == pytest.approx(20_000_000.0)  # re-frozen


def test_daily_loss_anchor_refreezes_once_from_first_live_sourcing(tmp_path):
    """v3-safety F1: 첫 틱 live 소싱 실패(output2 결손) + 양수 injected fallback 으로 동결된 앵커는
    당일 첫 성공 live 소싱에서 1회 재동결(무음 오염 치유). 이후 live 변동은 앵커를 못 움직인다."""
    eqbox = {"equity": None}  # tick1: output2 결손 → live_equity None
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0, equity_box=eqbox
    )
    ledger = LoopLedger()
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}
    order_tick(runtime, rt, managed, ledger=ledger, account_equity=100_000_000.0, now=_FRI_MIDDAY)
    assert ledger.session_anchor_equity_krw == pytest.approx(100_000_000.0)  # injected 동결
    assert ledger.session_anchor_live is False

    eqbox["equity"] = 5_000_000.0  # 소싱 회복 — 실계좌는 주입값의 1/20
    order_tick(runtime, rt, managed, ledger=ledger, account_equity=100_000_000.0, now=_FRI_MIDDAY)
    assert ledger.session_anchor_equity_krw == pytest.approx(5_000_000.0)  # 1회 재동결(치유)
    assert ledger.session_anchor_live is True

    eqbox["equity"] = 9_000_000.0  # 이후 live 변동은 분모 불변(그 날 고정)
    order_tick(runtime, rt, managed, ledger=ledger, account_equity=100_000_000.0, now=_FRI_MIDDAY)
    assert ledger.session_anchor_equity_krw == pytest.approx(5_000_000.0)


def test_daily_loss_anchor_rejects_nonfinite_equity(tmp_path):
    """v3-safety F2: 비유한 equity(inf 주입)는 앵커로 동결되지 않는다 — durable persist 가
    fail-loud 재시작 brick 을 만드는 운영 함정 차단. 앵커 미동결 = 기존 inert 의미."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0)
    ledger = LoopLedger()
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}
    order_tick(
        runtime, rt, managed, ledger=ledger, account_equity=float("inf"), now=_FRI_MIDDAY
    )
    assert ledger.session_anchor_date == ""  # 동결 안 됨
    assert ledger.session_anchor_equity_krw == 0.0


def test_daily_loss_anchor_survives_restart_same_day(tmp_path):
    """L1 durable: a same-day restart restores the anchor from the durable store (a fresh ledger
    seeded from RuntimeState), so the denominator does not re-anchor to a mid-day equity."""
    from stockbot.position.position_store import RuntimeState, RuntimeStateStore

    store = RuntimeStateStore(tmp_path / "state")
    store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        session_anchor_equity_krw=10_000_000.0, session_anchor_date="2026-05-29",
    ))
    loaded = store.load()
    # The loop seeds the ledger from the durable store at boot (order_loop.py boot ledger seed).
    ledger = LoopLedger(
        session_anchor_equity_krw=loaded.session_anchor_equity_krw,
        session_anchor_date=loaded.session_anchor_date,
    )
    eqbox = {"equity": 5_000_000.0}  # a DIFFERENT mid-day equity on the restart tick
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0, equity_box=eqbox
    )
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    # same day -> the restored anchor is kept, NOT overwritten by the 5M mid-day equity.
    assert ledger.session_anchor_equity_krw == pytest.approx(10_000_000.0)
    assert report.daily_pnl_pct == pytest.approx(0.15)  # (71500-70000)*10 / 10M (restored anchor)


# --------------------------- in-place synthetic-stop moves ---------------------------


def test_hold_updates_high_water_in_place(tmp_path):
    """A HOLD with a new high carries the high-water UP in place (so a later trail has the mark)."""
    # M-U9(bd0a596): arm_r 0.75→0.35 → BE arming 임계 = entry+0.35*R = 70350. 원 의도(순수 HOLD 가
    # high-water 만 in-place 상향·stop 불변)를 보존하려 arm 미만 70300(+0.3R)으로 조정(70500 은 이제
    # breakeven_armed 로 stop 을 70000 으로 올려 "unchanged" 계약을 깬다).
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70300.0)
    managed = {SYM: _position()}  # entry 70000, high 70000; price 70300 (above stop, below tp1·BE arm)
    order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    assert _lk.get(managed, SYM).high_water_price == 70300.0
    assert _lk.get(managed, SYM).current_stop == 69000.0  # unchanged


def test_runner_trail_raises_stop_in_place(tmp_path):
    """A RUNNER whose trail clears the current stop raises it IN PLACE — the synthetic stop moves,
    no SELL (raise-only, no exit)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=73000.0)
    pos = _position(
        current_stop=70000.0, high=70000.0, state=PositionState.RUNNER
    )  # R 1000, trail_r 1.0 -> trail at 73000 = 72000 > 70000
    managed = {SYM: pos}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    assert _lk.get(managed, SYM).current_stop == 72000.0  # raised in place
    assert report.exits_submitted == 0
    assert report.manage_evals[SYM].action == PositionAction.TRAIL.value


# --------------------------- MTM daily-loss bridge ---------------------------


def test_mtm_unrealized_feeds_daily_pnl(tmp_path):
    """Unrealized P&L is marked: a position up 1000/share * 10 = +10000 on 10M equity = +0.1%."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0)
    # A wide stop keeps the position in HOLD (no TP/stop) so the tick just marks unrealized P&L.
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}
    report = order_tick(
        runtime, rt, managed, account_equity=10_000_000.0, now=_FRI_MIDDAY
    )
    assert report.mtm_unrealized_krw == pytest.approx(15000.0)  # (71500-70000)*10
    assert report.daily_pnl_pct == pytest.approx(0.15)
    assert report.daily_loss_breached is False


def test_mtm_breach_alerts_and_flags(tmp_path):
    """A marked loss past the daily limit flags breached + alerts (deduped). This order_tick-level
    computation does NOT touch the kill file itself; the breach flag it returns DRIVES the loop-layer
    auto-trip (R2-a, env AUTO_KILL_ON_BREACH — release is manual). The entry RiskEngine blocks entries
    on the breach regardless."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=50000.0)
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}  # price 50000 > stop -> no exit
    alerts: list[str] = []
    report = order_tick(
        runtime, rt, managed, account_equity=1_000_000.0, alert=alerts.append, now=_FRI_MIDDAY
    )
    assert report.mtm_unrealized_krw == pytest.approx(-200000.0)  # (50000-70000)*10
    assert report.daily_pnl_pct == pytest.approx(-20.0)
    assert report.daily_loss_breached is True
    assert any("daily loss limit breached" in a for a in alerts)


def test_mtm_falls_back_to_injected_pnl_without_equity(tmp_path):
    """With account_equity 0 (the live default until output2 sourcing) the MTM cannot compute a
    percent, so the injected daily_pnl_pct is used — keeping the bridge inert live, not crashing."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70500.0)
    managed = {SYM: _position()}
    report = order_tick(
        runtime, rt, managed, account_equity=0.0, daily_pnl_pct=-3.0, now=_FRI_MIDDAY
    )
    assert report.daily_pnl_pct == -3.0  # fallback (equity 0)
    assert report.daily_loss_breached is True  # -3 <= -2 limit


# --------------------------- stale-protection backstop (synthetic-stop data-gap guard) ---------------------------

# A wide-stop position: entry 70000, stop 60000 -> R 10000, tp1 80000 (far, so a mid price HOLDs).
# Danger zone = 60000 < last <= 60000 + 0.5*10000 = 65000.
# F-6: 판정 축 = 경과 초. grace 30s — 테스트는 now 를 timedelta 로 전진시켜 에피소드 시간을 굴린다
# (blind_since 는 **첫 unpriced 관측 시각**에 찍히므로 경과는 그 시각 기준).
_TICKS2 = StaleProtectionParams(unpriced_grace_sec=30.0)


def _t(sec: float) -> datetime:
    return _FRI_MIDDAY + timedelta(seconds=sec)


def _stale_pos():
    return _position(entry=70000.0, stop=60000.0)


def test_stale_near_stop_triggers_protective_exit(tmp_path):
    """Blind for >= ticks while the last seen price was in the danger zone (near the stop) ->
    preemptive protective market SELL + CRITICAL alert (the synthetic stop's data-gap backstop)."""
    runtime, rt, _, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=63000.0)
    ledger = LoopLedger()
    alerts: list[str] = []
    managed = {SYM: _stale_pos()}

    # tick 1: priced at 63000 (danger zone, above stop) -> HOLD, last_price recorded.
    r1 = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                    alert=alerts.append, now=_FRI_MIDDAY)
    assert r1.exits_submitted == 0 and ledger.last_price[SYM] == 63000.0

    pbox["price"] = None  # feed goes dark
    r2 = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                    alert=alerts.append, now=_t(10))  # blind_since=t+10 · elapsed 0 < 30 -> no exit
    r3 = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                    alert=alerts.append, now=_t(45))  # elapsed 35s >= 30 -> ESCALATE

    assert r2.exits_submitted == 0
    assert r3.exits_submitted == 1
    assert r3.exit_submissions[SYM].action == "stale_protective_exit"
    assert any("STALE PROTECTIVE EXIT" in a for a in alerts)


def test_stale_far_from_stop_no_exit(tmp_path):
    """A position far ABOVE its stop was not in danger — a data gap there never auto-exits."""
    runtime, rt, _, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)  # > 65000
    ledger = LoopLedger()
    managed = {SYM: _stale_pos()}

    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_FRI_MIDDAY)
    pbox["price"] = None
    for i in range(4):  # sustained blindness (총 90s+), but the last price was far from the stop
        r = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                       now=_t(10 + 30 * i))
    assert r.exits_submitted == 0
    assert _lk.has(managed, SYM)


def test_stale_disabled_is_alert_only(tmp_path):
    """enabled=False falls back to alert-only: even blind in the danger zone, no auto-exit."""
    runtime, rt, _, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=63000.0)
    ledger = LoopLedger()
    managed = {SYM: _stale_pos()}
    off = StaleProtectionParams(enabled=False, unpriced_grace_sec=30.0)

    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=off, now=_FRI_MIDDAY)
    pbox["price"] = None
    for i in range(4):
        r = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=off,
                       now=_t(10 + 30 * i))
    assert r.exits_submitted == 0
    assert r.manage_evals[SYM].priced is False  # gap still surfaced


def test_stale_no_last_price_no_exit(tmp_path):
    """A position never priced (no last-known sighting) cannot be assessed for danger -> never
    auto-exits, however long the gap (we do not guess where it is)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=None)  # blind from t0
    ledger = LoopLedger()
    managed = {SYM: _stale_pos()}
    for i in range(5):
        r = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                       now=_t(30 * i))
    assert r.exits_submitted == 0
    assert SYM not in ledger.last_price


def test_priced_tick_resets_staleness(tmp_path):
    """A good tick between gaps resets the consecutive-unpriced counter (so a flicker never
    accumulates to an escalation)."""
    runtime, rt, _, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=63000.0)
    ledger = LoopLedger()
    managed = {SYM: _stale_pos()}

    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_FRI_MIDDAY)
    assert ledger.staleness[SYM] == 0
    pbox["price"] = None
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_t(10))
    assert ledger.staleness[SYM] == 1 and SYM in ledger.blind_since
    pbox["price"] = 63000.0  # feed recovers
    r = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_t(20))
    assert ledger.staleness[SYM] == 0  # reset
    assert SYM not in ledger.blind_since  # F-6: 에피소드 종료(경과가 이어붙지 않음)
    assert r.exits_submitted == 0


def test_stale_exit_not_duplicated_while_working(tmp_path):
    """Once a stale protective SELL is working, further blind ticks do not submit a second."""
    runtime, rt, _, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=63000.0)
    ledger = LoopLedger()
    managed = {SYM: _stale_pos()}

    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_FRI_MIDDAY)
    pbox["price"] = None
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_t(10))   # 에피소드 시작
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_t(45))   # 35s >= 30 -> exit
    r4 = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2, now=_t(80))

    assert r4.exits_submitted == 0  # working-SELL guard
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1


def test_prolonged_blindness_emits_data_stale_alert(tmp_path):
    """A managed position blind beyond data_stale_ticks (even FAR from its stop, so no auto-exit)
    is surfaced with a ONE-SHOT DATA_STALE alert — never silently held forever — and re-arms after
    the feed recovers."""
    runtime, rt, _, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}  # 68000 far above danger zone (<=55000)
    ledger = LoopLedger()
    params = StaleProtectionParams(unpriced_grace_sec=30.0, stale_alert_sec=60.0)
    alerts: list[str] = []

    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=params,
               alert=alerts.append, now=_FRI_MIDDAY)  # priced -> HOLD, last_price recorded
    pbox["price"] = None
    last = None
    for i in range(4):  # sustained blindness — 에피소드 t+10 시작 · 마지막 틱 elapsed 90s >= 60
        last = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=params,
                          alert=alerts.append, now=_t(10 + 30 * i))

    assert last.exits_submitted == 0  # far from the stop -> NOT auto-exited
    assert len([a for a in alerts if "DATA STALE" in a]) == 1  # one-shot (deduped)

    pbox["price"] = 68000.0  # feed recovers -> the DATA_STALE alert re-arms
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=params,
               alert=alerts.append, now=_t(130))
    assert SYM not in ledger.alerted_stale


def test_full_exit_pop_clears_stale_ledger_state(tmp_path):
    """A FULL exit that POPS a position CLEARS its single-consumer stale-protection counts
    (staleness / alerted_stale) right at the pop, mirroring the naked_ticks / exit_deferred_ticks /
    protect_unknown_ticks prunes — otherwise the count leaks into a same-symbol re-entry (see the
    end-to-end test below). ``last_price`` is INTENTIONALLY preserved here: it is also the
    gross-exposure market-price fallback, so it is pruned by bot-relevance in ``order_tick`` (once the
    symbol carries no bot exposure), not unconditionally on the pop."""
    runtime, rt, _, _ = _rt(tmp_path)
    ledger = LoopLedger()
    managed = {SYM: _stale_pos()}  # entry 70000, stop 60000
    # Simulate the tail of a >=ticks blind episode that ended with the position near its stop.
    ledger.staleness[SYM] = 5
    ledger.last_price[SYM] = 63000.0
    ledger.alerted_stale.add(SYM)
    # A FILLED protective SELL for the WHOLE position (position_qty_at_submit == qty_open) -> full pop.
    rt.observe.osm.register(
        order_id="sell-old", run_id=runtime.run_id, symbol=SYM, side=Side.SELL,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("sell-old")
    rt.observe.osm.acknowledge("sell-old")
    rt.observe.osm.record_fill("sell-old", fill_qty=10, fill_price=62000.0)
    rt.sidecar.register_intent(
        order_id="sell-old", symbol=SYM, side=Side.SELL, qty_at_submit=10,
        created_at_utc="2026-05-29T05:00:00+00:00", position_qty_at_submit=10,
    )

    rows = _apply_exit_fills(rt, managed, ledger, alert=None)

    assert not _lk.has(managed, SYM)  # full exit popped the position
    assert rows and rows[0].closed is True
    # the single-consumer stale-protection counts are GONE (no carry-over to a re-entry)
    assert SYM not in ledger.staleness
    assert SYM not in ledger.alerted_stale
    # last_price is the dual-consumer market cache — NOT cleared at the pop (order_tick prunes it)
    assert ledger.last_price[SYM] == 63000.0


def test_reentry_after_stale_pop_fires_no_spurious_sell(tmp_path):
    """End-to-end: a position closed DURING a blind episode (staleness >= ticks, last_price near its
    stop), then the SAME symbol RE-ENTERS. The fresh position's first unpriced tick must NOT inherit
    the closed position's leaked staleness/last_price and fire a spurious protective SELL — the pop
    cleared the per-symbol stale-protection ledger state. Without the fix this flattens a brand-new,
    healthy position (r5.exits_submitted == 1)."""
    runtime, rt, hbox, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=63000.0)
    ledger = LoopLedger()
    alerts: list[str] = []
    managed = {SYM: _stale_pos()}  # entry 70000, stop 60000 -> danger zone 60000 < last <= 65000

    # ticks 1-3: record a last_price in the danger zone, go blind, escalate to a stale protective SELL.
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
               alert=alerts.append, now=_FRI_MIDDAY)  # priced 63000 -> last_price recorded
    assert ledger.last_price[SYM] == 63000.0
    pbox["price"] = None
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
               alert=alerts.append, now=_t(10))  # 에피소드 시작 · elapsed 0 < 30
    r3 = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                    alert=alerts.append, now=_t(45))  # elapsed 35s >= 30 -> stale protective SELL
    assert r3.exits_submitted == 1

    # tick 4: the feed recovers and the SELL fills (balance flat) -> the position POPS while its
    # staleness/last_price still hold the blind-episode values (D'' pops before F could reset them).
    pbox["price"] = 63000.0
    hbox["rows"] = []
    order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
               alert=alerts.append, now=_t(60))
    assert not _lk.has(managed, SYM)  # closed
    assert SYM not in ledger.staleness and SYM not in ledger.last_price  # cleared on the pop
    assert SYM not in ledger.blind_since  # F-6: 에피소드도 pop 에서 종료

    # tick 5: the SAME symbol RE-ENTERS (a fresh BUY fills) and the tick is unpriced. The fresh
    # position's danger zone again contains the OLD last_price (63000); the leaked staleness would be
    # >= ticks. The pop's clearing is what keeps a spurious protective SELL from firing.
    rt.observe.osm.register(
        order_id="buy-reentry", run_id=runtime.run_id, symbol=SYM, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit("buy-reentry")
    rt.observe.osm.acknowledge("buy-reentry")
    rt.observe.osm.record_fill("buy-reentry", fill_qty=10, fill_price=70000.0)
    rt.sidecar.register_intent(
        order_id="buy-reentry", symbol=SYM, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00",
        decision=_decision(runtime.run_id, entry=70000.0, stop=60000.0),
    )
    hbox["rows"] = [_balance_row(SYM, 10)]
    pbox["price"] = None  # unpriced re-entry tick -> goes through _stale_protection
    r5 = order_tick(runtime, rt, managed, ledger=ledger, stale_protection=_TICKS2,
                    alert=alerts.append, now=_FRI_MIDDAY)

    assert _lk.has(managed, SYM)                      # the fresh position was built
    assert _lk.get(managed, SYM).current_stop == 60000.0  # the NEW position's stop (not a leftover)
    assert ledger.staleness[SYM] == 1          # fresh count starts from 0, not the leaked 2
    assert r5.exits_submitted == 0             # NO spurious protective SELL
    sells = [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]
    assert len(sells) == 1  # only the OLD (filled) stale SELL — none for the healthy re-entry


def test_full_exit_with_residual_holding_preserves_last_price_for_gross(tmp_path):
    """Codex /codex-safety MAJOR: ``last_price`` is NOT stale-protection-only — it is ALSO the
    gross-exposure market-price fallback (_compute_gross_exposure). A FULL exit can leave RESIDUAL
    bot-owned shares (the holding exceeded the managed qty — the documented divergence). last_price
    must SURVIVE the pop while that residual exposure remains, else the RG-M2 gross cap under-marks
    the residual naked inventory off cost basis / a zero broker price. It is pruned only once the
    symbol carries no bot exposure (which is also when a re-entry first becomes possible)."""
    # tick 1: priced -> record last_price; managed 10 while the broker holds 12 (2 unmanaged bot shares).
    runtime, rt, hbox, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 12, avg=50000.0)], price=63000.0)
    ledger = LoopLedger()
    managed = {SYM: _position(qty=10, entry=70000.0, stop=60000.0)}  # 63000 > stop -> HOLD
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert ledger.last_price[SYM] == 63000.0

    # Force a FULL exit of the managed 10 (seed a FILLED SELL keyed off the position baseline); 2 shares
    # remain. Go unpriced (no snapshot) with cost basis 50000 so gross MUST use a fallback.
    rt.observe.osm.register(order_id="sell-x", run_id=runtime.run_id, symbol=SYM, side=Side.SELL,
                            order_type=OrderType.MARKET, order_qty=10)
    rt.observe.osm.submit("sell-x")
    rt.observe.osm.acknowledge("sell-x")
    rt.observe.osm.record_fill("sell-x", fill_qty=10, fill_price=62000.0)
    rt.sidecar.register_intent(order_id="sell-x", symbol=SYM, side=Side.SELL, qty_at_submit=12,
                               created_at_utc="2026-05-29T05:00:00+00:00", position_qty_at_submit=10)
    hbox["rows"] = [_balance_row(SYM, 2, avg=50000.0)]  # 2 residual bot-owned shares
    pbox["price"] = None  # unpriced -> gross falls back
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)

    assert not _lk.has(managed, SYM)                                  # full exit popped the position
    assert ledger.last_price[SYM] == 63000.0                  # PRESERVED — residual bot exposure remains
    assert any(r.symbol == SYM and r.qty == 2 for r in report.naked_findings)  # residual surfaced (fail-loud)
    # the gross cap marks the 2 residual shares at the preserved market sighting (63000), NOT cost basis
    # 50000 (which clearing last_price would have forced) — conservative for an appreciated holding.
    assert report.gross_exposure_krw == pytest.approx(2 * 63000.0)
    assert report.gross_exposure_priced_fully is False


# --------------------------- S8 Risk Reviewer fixes ---------------------------


def test_live_equity_sourced_from_balance_output2(tmp_path):
    """MAJOR-2 (closed): the equity denominator is sourced LIVE from the balance output2
    (tot_evlu_amt), so the daily-loss MTM tracks the real account — the injected value is only a
    fallback when the summary is absent."""
    # position up 1500/share * 10 = +15000 unrealized; live equity 10M -> +0.15%.
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0, equity=10_000_000.0
    )
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}  # wide stop -> HOLD, just marks unrealized
    report = order_tick(
        runtime, rt, managed, account_equity=0.0, now=_FRI_MIDDAY  # injected 0 -> overridden by live
    )
    assert report.mtm_unrealized_krw == pytest.approx(15000.0)
    assert report.daily_pnl_pct == pytest.approx(0.15)  # 15000 / 10_000_000 * 100 (LIVE equity)


def test_live_cash_sourced_from_balance_output2(tmp_path):
    # A4: 같은 balance output2의 dnca_tot_amt(예수금)를 cash로 소싱 → OrderTickReport에 관측.
    # (이 하니스는 dnca_tot_amt=equity로 빌드하므로 deposit_cash == equity). 결정엔 미사용(foundation).
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0, equity=10_000_000.0
    )
    report = order_tick(runtime, rt, {}, account_equity=0.0, now=_FRI_MIDDAY)
    assert report.deposit_cash_krw == pytest.approx(10_000_000.0)


def test_no_cash_view_when_output2_absent(tmp_path):
    # output2 부재 → cash=None → report.deposit_cash_krw=None(날조 안 함, equity fallback과 동형).
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0)  # equity=None
    report = order_tick(runtime, rt, {}, account_equity=5_000_000.0, now=_FRI_MIDDAY)
    assert report.deposit_cash_krw is None


def test_no_live_equity_falls_back_to_injected(tmp_path):
    """No output2 summary -> equity is None -> the injected account_equity is used (degrades to
    the caller's value, never crashes)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=71500.0)  # equity=None
    managed = {SYM: _position(entry=70000.0, stop=40000.0)}
    report = order_tick(
        runtime, rt, managed, account_equity=1_000_000.0, now=_FRI_MIDDAY  # injected used
    )
    assert report.daily_pnl_pct == pytest.approx(1.5)  # 15000 / 1_000_000 * 100 (injected)


def test_partial_then_full_sell_realizes_once(tmp_path):
    """Coverage gap: a SELL that fills partially THEN fully books realized P&L exactly ONCE at
    completion (= (fill - entry) * total) and pops; the partial tick books nothing."""
    runtime, rt, hbox, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    ledger = LoopLedger()
    managed = {SYM: _position(qty=10)}

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # submit SELL qty 10
    hbox["rows"] = [_balance_row(SYM, 6)]  # 4 of 10 sold (partial)
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert _lk.get(managed, SYM).qty_open == 6
    assert ledger.realized_pnl_krw == 0.0  # not booked on the partial

    hbox["rows"] = []  # remaining 6 sold (full)
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert not _lk.has(managed, SYM)  # closed
    # R3-s2 L2: NET of KR costs — gross (68000-70000)*10 = -20000, net -21567 (comm 207 + STT 1360).
    assert ledger.realized_pnl_krw == pytest.approx(-21567.0)  # booked once at completion


# --------------------------- redaction ---------------------------


def test_exit_report_redacted_has_no_secrets(tmp_path):
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    managed = {SYM: _position()}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    blob = repr(report.redacted())
    assert "exit_submissions" in report.redacted()
    assert "mtm" in report.redacted()
    assert "s" * 180 not in blob and "k" * 36 not in blob and ACCT not in blob


def test_partial_exit_fill_reduces_position_and_realizes(tmp_path):
    """S6b: a TP1 PARTIAL_EXIT SELL that fills reduces the position to qty_at_submit - exit_qty
    (KEEPS managing the remainder) and books realized P&L for the partial qty exactly once."""
    runtime, rt, hbox, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=71000.0)
    ledger = LoopLedger()
    managed = {SYM: _position()}  # entry 70000, tp1 71000 -> exit_qty 4

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)  # submit TP1 SELL(4)
    assert _lk.get(managed, SYM).qty_open == 10  # deferred
    hbox["rows"] = [_balance_row(SYM, 6)]  # 4 sold (TP1 partial filled)
    report = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)

    assert _lk.has(managed, SYM)                       # still managed (partial, not closed)
    assert _lk.get(managed, SYM).qty_open == 6           # reduced by the partial exit_qty
    assert _lk.get(managed, SYM).state == PositionState.TP1_LOCKED
    # R3-s2 L2: NET of KR costs — gross (71000-70000)*4 = 4000, net 3347.4 (comm 84.6 + STT 568).
    assert ledger.realized_pnl_krw == pytest.approx(3347.4)  # booked once for the partial qty
    fr = report.exit_fills[0]
    assert fr.closed is False and fr.realized_krw == pytest.approx(3347.4)


def test_tp1_tp2_stop_ladder_end_to_end(tmp_path):
    """S6b end-to-end: TP1 partial -> TP2 partial -> trail -> stop full-exit. Each ladder step
    submits one SELL, the fill reduces the position + the next step proceeds, realized accumulates,
    and the position finally pops. Verifies the deferred-PARTIAL state machine over many ticks."""
    runtime, rt, hbox, pbox = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70000.0)
    ledger = LoopLedger()
    # entry 100k-scale: use the _position default (entry 70000, stop 69000 -> R 1000).
    # tp1 = 71000 (exit 4), tp2 = 72000 (exit of remaining 6 * 0.5 = 3).
    managed = {SYM: _position(qty=10)}

    # TP1: price 71000 -> PARTIAL_EXIT(4)
    pbox["price"] = 71000.0
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)   # submit TP1 SELL(4)
    hbox["rows"] = [_balance_row(SYM, 6)]                               # 4 sold
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)   # apply -> qty 6, TP1_LOCKED
    assert _lk.get(managed, SYM).qty_open == 6 and _lk.get(managed, SYM).state == PositionState.TP1_LOCKED

    # TP2: price 72000 -> PARTIAL_EXIT(3) of the remaining 6
    pbox["price"] = 72000.0
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)   # submit TP2 SELL(3)
    hbox["rows"] = [_balance_row(SYM, 3)]                               # 3 more sold
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)   # apply -> qty 3, RUNNER
    assert _lk.get(managed, SYM).qty_open == 3 and _lk.get(managed, SYM).state == PositionState.RUNNER

    # stop: price drops to the trailed stop -> FULL_EXIT(3)
    stop_now = _lk.get(managed, SYM).current_stop
    pbox["price"] = stop_now - 100.0
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)   # submit FULL_EXIT SELL(3)
    hbox["rows"] = []                                                   # all sold
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)    # apply -> pop

    assert not _lk.has(managed, SYM)                  # fully closed after the ladder
    assert ledger.realized_pnl_krw > 0         # net profit across the ladder


# --------------------------- in-run managed deficit (Codex shakeout #5) ---------------------------


def test_full_exit_deficit_caps_sell_to_attributable(tmp_path):
    """Codex shakeout #5: the bot-attributable holding (6) is SMALLER than the position's qty_open
    (10). Submitting the full 10 would over-sell -> broker REJECT -> ZERO shares protected. The
    SELL is capped to the attributable 6 and a CRITICAL deficit alert fires."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 6)], price=68000.0)
    alerts: list[str] = []
    managed = {SYM: _position()}  # qty_open 10, only 6 attributable
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    assert report.exits_submitted == 1
    sub = report.exit_submissions[SYM]
    assert sub.submitted is True and sub.action == "full_exit"
    assert sub.qty == 6                                   # capped — protect everything held
    assert any("MANAGED DEFICIT" in a for a in alerts)    # loud, operator triage


def test_full_exit_zero_attributable_blocks_sell_loud(tmp_path):
    """Codex shakeout #5 (degenerate): NOTHING attributable is held — a SELL would reject or sell
    shares the bot does not own. No SELL is submitted; the deficit surfaces as a CRITICAL alert
    and the position stays managed (operator triage), never silently dropped."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[], price=68000.0)  # nothing held
    alerts: list[str] = []
    managed = {SYM: _position()}
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    assert report.exits_submitted == 0
    sub = report.exit_submissions[SYM]
    assert sub.submitted is False and sub.action == "deficit_no_shares"
    assert any("MANAGED DEFICIT" in a for a in alerts)
    assert _lk.has(managed, SYM)                                  # never silently un-managed
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.SELL]


def test_deficit_capped_full_exit_fill_pops_no_phantom(tmp_path):
    """deep-review MAJOR (phantom position): a deficit-capped FULL_EXIT (held 6 < qty_open 10,
    SELL capped to 6) must POP the position when the capped SELL fills — the 4-share 'remainder'
    does not exist at the broker, and keeping it managed would feed _compute_mtm/daily-loss with
    phantom P&L every tick until restart."""
    runtime, rt, hbox, _ = _rt(tmp_path, rows=[_balance_row(SYM, 6)], price=68000.0)
    ledger = LoopLedger()
    alerts: list[str] = []
    managed = {SYM: _position()}  # qty_open 10, only 6 attributable

    r1 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)
    assert r1.exit_submissions[SYM].qty == 6  # capped (protect everything held)

    hbox["rows"] = []  # the capped SELL filled -> balance flat
    r2 = order_tick(runtime, rt, managed, ledger=ledger, alert=alerts.append, now=_FRI_MIDDAY)

    assert not _lk.has(managed, SYM)                 # POPPED — no phantom 4-share remainder
    fr = r2.exit_fills[0]
    assert fr.closed is True and fr.filled_qty == 6 and fr.new_qty_open == 0
    # R3-s2 L2: NET of KR costs — gross (68000-70000)*6 = -12000, net -12940.2 (comm 124.2 + STT 816).
    assert fr.realized_krw == pytest.approx(-12940.2)
    # tick 3: nothing managed -> no phantom MTM contribution
    r3 = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert r3.manage_evals == {}


def test_partial_exit_deficit_no_shares_does_not_consume_tp_rung(tmp_path):
    """deep-review NIT: zero-attributable PARTIAL_EXIT (deficit_no_shares) must NOT advance the
    TP state/stop in place — the rung would be marked done with zero shares sold and never re-ask."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[], price=71000.0)  # TP1 zone, nothing held
    alerts: list[str] = []
    pos = _position()  # entry 70000, R 1000 -> TP1 at 71000
    managed = {SYM: pos}
    report = order_tick(runtime, rt, managed, alert=alerts.append, now=_FRI_MIDDAY)

    sub = report.exit_submissions[SYM]
    assert sub.submitted is False and sub.action == "deficit_no_shares"
    assert _lk.get(managed, SYM).state == PositionState.INITIAL_RISK   # rung NOT consumed
    assert _lk.get(managed, SYM).current_stop == pos.current_stop       # stop untouched
    assert any("MANAGED DEFICIT" in a for a in alerts)


# --------------------------- RG-M2: gross exposure observation ---------------------------


def test_order_tick_reports_gross_exposure(tmp_path):
    """A managed position's market value is surfaced as OrderTickReport.gross_exposure_krw/pct
    (RG-M2 Stage A observation — no behavior change). 10 shares * 70_000 = 700_000; / 10M = 7%."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 10)], price=70000.0, equity=10_000_000.0
    )
    managed = {SYM: _position(qty=10, entry=70000.0, stop=69000.0)}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    assert report.gross_exposure_krw == 700_000.0
    assert report.gross_exposure_pct == pytest.approx(7.0)
    assert report.gross_exposure_priced_fully is True


def test_order_tick_gross_exposure_inert_without_equity(tmp_path):
    """With no live equity (output2 absent, account_equity 0) the pct is reported 0 (inert), never
    a fabricated mark — the gross KRW is still aggregated for observation."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70000.0)  # no equity
    managed = {SYM: _position(qty=10, entry=70000.0, stop=69000.0)}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    assert report.gross_exposure_krw == 700_000.0
    assert report.gross_exposure_pct == 0.0  # equity unsourced -> inert


def test_order_tick_gross_counts_naked_boot_blocked_holding(tmp_path):
    """Codex /codex-safety CRITICAL fix: a bot-owned HELD symbol with NO managed Position (a
    boot-blocked clamp/surplus survivor) still occupies capital and MUST count toward gross — the
    old managed-only aggregate would have read it as 0 and let a new entry pile on top of it."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row("000660", 100, avg=10000.0)], price=10000.0,
        equity=10_000_000.0,
    )
    # managed is EMPTY; the holding is bot-owned only via boot_blocked (not external).
    report = order_tick(runtime, rt, {}, boot_blocked=["000660"], now=_FRI_MIDDAY)

    assert "000660" not in report.managed_symbols
    assert report.gross_exposure_krw == 1_000_000.0  # 100 * 10_000, counted despite no Position
    assert report.gross_exposure_pct == pytest.approx(10.0)


# --------------------------- flow/10: TradeJournalSink 가산성(order-path 무변경) ---------------------------


def test_journal_sink_does_not_change_order_path(tmp_path):
    """flow/10 가산성: journal=sink 를 붙인 FULL_EXIT 틱이 order-path 결과(제출/포지션/리포트)를 1bit도
    바꾸지 않고, 부가로 TradeEvent(EXIT_SIGNAL)만 흘린다. 동일 시나리오를 journal 有/無로 각각 돌려
    (별 OSM/managed) exit_submissions·managed·realized 가 동일함을 실증한다."""
    # without journal
    rt_runtime_a, rt_a, _, _ = _rt(tmp_path / "a", rows=[_balance_row(SYM, 10)], price=68000.0)
    managed_a = {SYM: _position()}
    rep_a = order_tick(rt_runtime_a, rt_a, managed_a, now=_FRI_MIDDAY)

    # with journal — in-session 진입을 모사해 trade_id 를 부여(seeded 포지션엔 build 이력이 없으므로).
    rt_runtime_b, rt_b, _, _ = _rt(tmp_path / "b", rows=[_balance_row(SYM, 10)], price=68000.0)
    sink = TradeJournalSink(tmp_path / "journal")
    sink.trade_id_by_symbol[SYM] = "entry-oid-1"
    managed_b = {SYM: _position()}
    rep_b = order_tick(rt_runtime_b, rt_b, managed_b, now=_FRI_MIDDAY, journal=sink)

    # order-path 결과 동일(가산성): 제출 수·동작·수량·잔존 관리 포지션·realized.
    assert rep_a.exits_submitted == rep_b.exits_submitted == 1
    assert rep_a.exit_submissions[SYM].action == rep_b.exit_submissions[SYM].action == "full_exit"
    assert rep_a.exit_submissions[SYM].qty == rep_b.exit_submissions[SYM].qty == 10
    assert rep_a.managed_symbols == rep_b.managed_symbols == frozenset({SYM})
    assert managed_a[SYM].current_stop == managed_b[SYM].current_stop  # 미변형(deferred)
    assert rep_a.mtm_realized_krw == rep_b.mtm_realized_krw

    # 부가 emit: EXIT_SIGNAL 한 건이 trade_events 날짜파티션으로 흘렀다(주문 경로 무관·관측 전용·D4: order_tick
    # 이 trading_date 로 bind → trade_events-<date>.jsonl). 파티션 span 으로 픽업.
    paths = trade_event_partition_paths(tmp_path / "journal")
    assert paths
    kinds = [
        json.loads(line)["event_type"]
        for p in paths for line in p.read_text(encoding="utf-8").splitlines() if line
    ]
    assert "EXIT_SIGNAL" in kinds


def test_journal_emit_failure_never_breaks_tick(tmp_path, monkeypatch):
    """fail-soft: sink emit 이 예외를 던져도 order tick 은 정상 완료(주문 보호 우선)."""
    rt_runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    sink = TradeJournalSink(tmp_path / "journal")

    def _boom(_event):
        raise OSError("disk full")

    monkeypatch.setattr(sink._writer, "emit", _boom)  # I/O 폭발 모사
    managed = {SYM: _position()}
    report = order_tick(rt_runtime, rt, managed, now=_FRI_MIDDAY, journal=sink)

    # emit 이 전부 실패해도 청산 제출은 정상.
    assert report.exits_submitted == 1
    assert report.exit_submissions[SYM].submitted is True


def test_journal_observe_method_exception_never_breaks_tick(tmp_path, monkeypatch):
    """fail-soft(call-site 층): observe_sync/observe_protect 자체가 (emit 도달 전) 예외를 던져도 order_loop
    의 phase try/except 가 잡아 order tick 은 정상 완료. inner _emit 이 아닌 바깥 가드를 직접 검증."""
    rt_runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=68000.0)
    sink = TradeJournalSink(tmp_path / "journal")
    sink.trade_id_by_symbol[SYM] = "entry-oid-1"

    def _boom(*_a, **_k):
        raise RuntimeError("logic bug inside observe_* before any emit")

    monkeypatch.setattr(sink, "observe_sync", _boom)
    monkeypatch.setattr(sink, "observe_protect", _boom)
    managed = {SYM: _position()}
    report = order_tick(rt_runtime, rt, managed, now=_FRI_MIDDAY, journal=sink)

    assert report.exits_submitted == 1  # observe_* 예외에도 주문 경로 생존
    assert report.exit_submissions[SYM].submitted is True


def test_journal_trade_closed_through_order_tick(tmp_path):
    """flow/10 통합(finding 5): 실 order_tick 2틱(제출→fill pop)을 거쳐 TRADE_CLOSED 가 기록되고, D'' pop
    직전 pre_exit 스냅샷에서 읽은 청산 직전 포지션으로 exit_reason(PROTECTIVE=current==initial)·
    realized_gross 가 정확. pre_exit capture-before-pop 배선의 실증(unit 의 hand-feed 가 아님)."""
    runtime, rt, hbox, _ = _rt(tmp_path / "rt", rows=[_balance_row(SYM, 10)], price=68000.0)
    sink = TradeJournalSink(tmp_path / "journal")
    sink.trade_id_by_symbol[SYM] = "entry-oid-1"  # in-session 진입 추적 모사(seeded 포지션)
    ledger = LoopLedger()
    managed = {SYM: _position()}  # current_stop == initial_stop (한 번도 raise 안 됨 → PROTECTIVE)

    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY, journal=sink)  # 틱1: SELL 제출 + 사유 스탬프
    hbox["rows"] = []  # SELL 체결 → 잔고 flat
    order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY, journal=sink)  # 틱2: fill 적용 → pop

    assert not _lk.has(managed, SYM)
    events = [
        json.loads(line)
        for p in trade_event_partition_paths(tmp_path / "journal")
        for line in p.read_text(encoding="utf-8").splitlines() if line
    ]  # D4: order_tick 이 trading_date 날짜파티션으로 bind
    closed = [e for e in events if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1
    out = closed[0]["payload"]
    assert out["exit_reason"] == "PROTECTIVE_STOP_HIT"  # pre_exit pos: current==initial
    assert out["closed_qty"] == 10
    assert out["pnl"]["realized_gross_pnl_krw"] == pytest.approx((68000.0 - 70000.0) * 10)


# --------------------------- S01-Q2b: 단타 EOD 강제청산 (live PROTECT) ---------------------------


_FRI_EOD = datetime(2026, 5, 29, 6, 19, tzinfo=UTC)  # 15:19 KST 금요일(거래일·컷오프 도달)


def _pos_strat(strategy_id, *, qty=10):
    return _dc.replace(_position(qty=qty), strategy_id=strategy_id)


def test_no_eod_forced_flat_for_any_strategy_live(tmp_path):
    """STR-3(단타 폐기): 15:19 강제청산 경로 삭제 — 마감 시각만으로는 어떤 전략도 청산하지 않는다.

    구 거동은 ``eod_flatten=True`` 전략(삭제된 단타 4행)을 컷오프에서 market SELL 했다. 당일 청산은
    `STRATEGY.md` §7-1 의 3경우(무효화·목표 도달·본절 stop)만 남는다.
    """
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70500.0)
    managed = {SYM: _pos_strat("S04_swing_breakout")}
    report = order_tick(runtime, rt, managed, now=_FRI_EOD)
    assert report.exits_submitted == 0
    assert report.manage_evals[SYM].reason != "session_forced_flat"
    assert _lk.has(managed, SYM)  # 오버나이트 이월(지평 상한은 STR-16 보유 상한이 담당)


def test_eod_untouches_swing_strategy_live(tmp_path):
    # 스윙(S04)·가격 stop 위 → 15:19 이어도 청산 없음(정상 manage HOLD).
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70500.0)
    managed = {SYM: _pos_strat("S04_swing_breakout")}
    report = order_tick(runtime, rt, managed, now=_FRI_EOD)
    assert report.exits_submitted == 0
    assert _lk.has(managed, SYM)  # 오버나이트 허용


def test_eod_noop_before_cutoff_live(tmp_path):
    # 구 컷오프(15:19) 前 시각에도 무접촉 — STR-3 이후엔 컷오프 자체가 없어 시각 무관으로 무접촉.
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=70500.0)
    managed = {SYM: _pos_strat("S04_swing_breakout")}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    assert report.exits_submitted == 0


# --------------------------- S0D-D1b: 선제 손절 (live PROTECT) ---------------------------

class _StubRvolFeed:
    """rvol 고정 반환 stub(선제 손절 거래량 게이트 테스트용). atr 는 None(manage 는 current_stop 사용)."""
    def __init__(self, rvol: float | None):
        self._rvol = rvol

    def get_rvol(self, symbol, today_volume=None):
        return self._rvol

    def get_atr(self, symbol):
        return None

    def get_rsi(self, symbol):
        return None


def _rt_rvol(tmp_path, *, rvol, price):
    import dataclasses as _d
    runtime, _base_rt, _hb, pb = _rt(tmp_path, rows=[_balance_row(SYM, 10)], price=price)
    # anticipatory_stop(order_loop fallback)는 manage 가 청산 안 함(exit_sub is None)일 때만 도달한다
    # (order_loop.py:4389 `exit_sub is None` 가드). 헌데 #6 역신호 청산(reverse_signal, M-U6)이
    # 구조이탈 포지션(price<structure_lo)에 대해 forecast EXIT lean(structure 축 + volume 축 = n_axes>=2)
    # 이면 tick 1 에 manage 층에서 선청산한다 → anticipatory fallback 을 선점. reverse_signal 은 다축 forecast
    # 가 확신을 가질 때(n_axes>=2 ∧ EXIT)만 발동하고, anticipatory 는 forecast 가 저확신(예: rvol 피드 부재로
    # volume 축 결손 → n_axes<2, NullIndicatorFeed live)일 때의 구조이탈 확정 fallback 이다. 이 wiring 테스트는
    # 그 fallback 분기(streak 영속·confirm 게이트·제출)를 격리 검증하므로 reverse_signal 을 끈다(Group 3 동형
    # "forecast 비차단 조건 주입"). ⚠️ prod 기본은 reverse_signal_enabled=True — 아래 latent 결합 참조.
    rt = build_order_runtime(
        runtime,
        manage_params=ManageParams(pyramid_conviction_gated=False, reverse_signal_enabled=False),
    )
    return runtime, _d.replace(rt, indicators=_StubRvolFeed(rvol)), pb


def _pos_band(strategy_id="S04_swing_breakout"):
    # structure_lo=70000·current_stop=68000 → band (68000, 70000). entry 71000.
    return _dc.replace(
        _position(qty=10, entry=71000.0, stop=68000.0), strategy_id=strategy_id, structure_lo=70000.0,
    )


def test_anticipatory_fires_after_confirm_polls_live(tmp_path):
    # 관측가 69500 ∈ band(구조 70000 아래·스톱 68000 위) 3연속 + rvol 2.0 → 선제청산.
    runtime, rt, _ = _rt_rvol(tmp_path, rvol=2.0, price=69500.0)
    managed = {SYM: _pos_band()}
    ledger = LoopLedger()
    r1 = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    r2 = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert r1.exits_submitted == 0 and r2.exits_submitted == 0  # streak 1,2 → HOLD
    r3 = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert r3.exits_submitted == 1  # 3폴째 → 선제청산
    assert r3.manage_evals[SYM].reason == "anticipatory_stop"


def test_anticipatory_holds_without_volume_live(tmp_path):
    # band 3연속이나 rvol 1.0 < 1.5 → HOLD.
    runtime, rt, _ = _rt_rvol(tmp_path, rvol=1.0, price=69500.0)
    managed = {SYM: _pos_band()}
    ledger = LoopLedger()
    for _ in range(3):
        r = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert r.exits_submitted == 0


def test_anticipatory_inert_without_structure_lo_live(tmp_path):
    # structure_lo=None(비-S01) → 영구 미적용.
    runtime, rt, _ = _rt_rvol(tmp_path, rvol=5.0, price=69500.0)
    managed = {SYM: _dc.replace(_position(qty=10, entry=71000.0, stop=68000.0), strategy_id="S04_swing_breakout")}
    ledger = LoopLedger()
    for _ in range(4):
        r = order_tick(runtime, rt, managed, ledger=ledger, now=_FRI_MIDDAY)
    assert r.exits_submitted == 0
