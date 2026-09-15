"""M-4 피라미딩(불타기) LIVE 배선(P6-4/5·submit-side) 테스트 — order-path 최상.

manage() 가 ADD 를 제안하면 라이브는 추가 BUY 1건을 제출하고(진입 BUY 와 동형 deferred-fill), 실제 잔고
성장이 관측되면 기존 Position 을 성장시킨다 — 총-1R 고정 스탑을 **실체결 avg/qty** 기준으로 재계산
(shadow ``_apply_pyramid_add`` 미러이되 체결은 실 fill). live 데이터는 구조적 0(NullIndicatorFeed 는
활성화 안 됨 → 진입 0 → 포지션 0 → ADD 0)이라 이 테스트들은 포지션/잔고를 직접 seed 해 ADD 경로를
집행한다. ADD 는 신규 노출 증가라 EXIT 과 달리 kill/session/gross 게이트를 받는다(진입과 동급).

⚠️ paper reconciler 제약(브로커 reconcile ★최난관): paper 브로커 뷰는 POSITION-LEVEL 이라 add BUY 를
OSM 에 등록하면 whole-holding 이 add order 에 귀속돼 QTY_OVER_ORDER diverge(실측). 따라서 add BUY 는
OSM 미등록 직접 제출 + 포지션 관측가 즉시 grow(shadow ``_apply_pyramid_add`` 동형). 계좌 잔고는 실 BUY 로
grow 된 포지션과 일치한다. order-level 실체결 재파생(정밀 1R)은 prod order-inquiry/§7 가상원장 후속.

분기표(게이트 x 크래시):
  A ADD verdict + gate PASS -> add BUY 제출 + 포지션 관측가 즉시 grow(총-1R stop 재계산·1R 정확)
  B/C/D/E kill·daily-loss·gross·session·working -> no_submit(게이트 차단·포지션 무변)
  submit_error -> 포지션 grow 안 함(계좌 무변·phantom 스탑 0)
  J/K 크래시 윈도우 -> boot 잔고 재조정(add 미체결=clamp 재입양·체결=re_adopt)
  raise-only: 어떤 경로에서도 stop 하향 0
"""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    _grow_pyramid_position,
    _position_for_setup,
    _reconcile_scale_in_markers,
    boot_rehydrate_or_halt,
    build_order_runtime,
    order_tick,
)
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.position.keys import make_position_key
from stockbot.position.models import ManageParams, Position, PositionAction, PositionState
from stockbot.position.position_store import LadderTrigger, PyramidAddMarker, RuntimeState
from stockbot.position.stop_manager import pyramid_new_stop
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.shared.kis.order_records import Holding, OrderExecution, OrderExecutionParseError
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"
SYM = "005930"

# 2026-05-29 Friday 14:00 KST = 05:00 UTC -> continuous session. Saturday -> outside session.
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
_SAT_MIDDAY = datetime(2026, 5, 30, 5, 0, tzinfo=UTC)

_EQ = 100_000_000.0  # 1억 — gross cap(100%) 안에서 add notional 여유


def _settings(tmp_path) -> Settings:
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL, "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",  # S4 E2 LIVE-only
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
            "ENABLE_TRADING": "true",
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
            # M-4 mechanics 테스트: conviction 게이트 OFF(추가 BUY 제출/kill/grow 집행 격리 검증 — 게이트
            # 자체는 test_s0d_m4_pyramiding.TestPyramidConvictionGate 가 축 주입으로 커버).
            "PYRAMID_CONVICTION_GATED": "false",
        },
        "test",
    )


def _balance_row(symbol: str, qty: int, avg: float) -> dict[str, str]:
    return {
        "pdno": symbol, "hldg_qty": str(qty),
        "pchs_avg_pric": str(int(avg)), "prpr": str(int(avg)), "ord_psbl_qty": str(qty),
    }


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


def _ack_with_odno(seq: int) -> dict:
    return {
        "rt_cd": "0", "msg_cd": "APBK0013",
        "output": {"ODNO": f"{117057 + seq:010d}", "KRX_FWDG_ORD_ORGNO": "91252",
                   "ORD_TMD": "121052"},
    }


def _router(*, holdings_box, price_box, order_response=None, equity):
    order_seq = [0]

    def _output2() -> list[dict[str, str]]:
        return [{"tot_evlu_amt": str(int(equity)), "dnca_tot_amt": str(int(equity))}] if equity else []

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
            return httpx.Response(200, json={"rt_cd": "0", "output1": [{
                "odno": "0000117057", "ord_qty": "50", "tot_ccld_qty": str(filled),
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
        if "order-rvsecncl" in path:
            return httpx.Response(200, json=_ack_with_odno(99))
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _rt(tmp_path, *, rows=(), price=None, order_response=None, equity=_EQ):
    holdings_box = {"rows": list(rows)}
    price_box = {"price": price}
    http = httpx.Client(
        transport=_router(
            holdings_box=holdings_box, price_box=price_box,
            order_response=order_response, equity=equity,
        )
    )
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    # M-4 mechanics: conviction 게이트 OFF(추가 BUY 집행/kill/grow 격리 — 게이트는 test_s0d_m4 커버).
    # _rt 는 편의상 build_order_runtime 에 manage_params 미전달(=기본)이라 여기서 명시 주입.
    order_rt = build_order_runtime(runtime, manage_params=ManageParams(pyramid_conviction_gated=False))
    return runtime, order_rt, holdings_box, price_box


def _armed_position(qty=100, *, entry=70000.0, stop=69000.0, current_stop=None, high=70500.0):
    """TP1_LOCKED 포지션(current_stop 미상향 상태) — ADD 트리거 격리(TP1/arm 선점 없음)."""
    return Position(
        run_id="paper-20260530T0600Z-ab12", symbol=SYM, entry_price=entry,
        initial_stop=stop, per_share_risk=entry - stop, qty_initial=qty, qty_open=qty,
        current_stop=current_stop if current_stop is not None else stop,
        high_water_price=high, state=PositionState.TP1_LOCKED,
    )


# ============================ A. submit path ============================


def test_add_ack_waits_for_balance_fill_before_growing_position(tmp_path):
    """ACK is order acceptance, not fill: keep the original Position + durable marker until the
    broker balance proves the added shares, then grow from the broker-reported aggregate average."""
    runtime, rt, holdings_box, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0
    )
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    managed = {SYM: pos}
    ledger = LoopLedger()
    report = order_tick(
        runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY, ledger=ledger
    )

    assert report.manage_evals[SYM].action == PositionAction.ADD.value
    assert report.adds_submitted == 1 and report.exits_submitted == 0
    add = report.pyramid_add_submissions[SYM]
    assert add.submitted is True and add.action == "add" and add.qty == 50  # floor(100 x 0.5)
    # ACK alone must never mutate fill-derived state.
    assert managed[SYM].qty_open == 100
    assert SYM in ledger.pyramid_add_markers

    # A later balance observation is the fill truth. 150 @ 70,500 implies the add filled 50 @ 71,500.
    holdings_box["rows"] = [_balance_row(SYM, 150, 70500.0)]
    second = order_tick(
        runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY, ledger=ledger
    )
    assert second.adds_submitted == 0
    grown = managed[SYM]
    assert grown.qty_open == 150
    assert grown.entry_price == pytest.approx((70000.0 * 100 + 71500.0 * 50) / 150)  # 70500
    expected_stop = pyramid_new_stop(70500.0, 100000.0, 150, 69000.0)  # 69833.33
    assert grown.current_stop == pytest.approx(expected_stop)
    assert grown.current_stop == pytest.approx(69833.333333, abs=1e-3)
    assert grown.current_stop > 69000.0  # raise-only: stop ROSE
    assert grown.pyramid_count == 1 and grown.qty_added_total == 50 and grown.last_add_qty == 50
    # 총-1R 정확 보존.
    assert grown.qty_open * (grown.entry_price - grown.current_stop) == pytest.approx(100000.0)
    assert SYM not in ledger.pyramid_add_markers
    # add BUY is NOT in the entry OSM (position-level paper reconciliation cannot attribute it).
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]


def test_add_partial_balance_fills_grow_monotonically_without_double_count(tmp_path):
    """Two balance deltas apply 20 then 30 shares; the one add increments pyramid_count once."""
    runtime, rt, holdings_box, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0
    )
    managed = {SYM: _armed_position()}
    ledger = LoopLedger()
    order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY, ledger=ledger)

    holdings_box["rows"] = [_balance_row(SYM, 120, 70250.0)]
    order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY, ledger=ledger)
    assert managed[SYM].qty_open == 120
    assert managed[SYM].pyramid_count == 1
    assert managed[SYM].last_add_qty == 20
    assert SYM in ledger.pyramid_add_markers

    holdings_box["rows"] = [_balance_row(SYM, 150, 70500.0)]
    order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY, ledger=ledger)
    assert managed[SYM].qty_open == 150
    assert managed[SYM].pyramid_count == 1
    assert managed[SYM].qty_added_total == 50
    assert managed[SYM].last_add_qty == 50
    assert SYM not in ledger.pyramid_add_markers


def test_manual_same_symbol_buy_is_not_attributed_without_odno_execution():
    """A position-level holding delta alone cannot prove the scale-in order filled."""
    managed = {SYM: _armed_position()}
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=50, price=71500.0, expected_pyramid_count=1,
        orig_qty_open=100, trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
        broker_order_no="0000117057", org_no="91252",
    )
    ledger = LoopLedger(pyramid_add_markers={SYM: marker})

    _reconcile_scale_in_markers(
        managed, ledger, (Holding(SYM, 120, 70250.0, 70250.0),), client=None,
    )

    assert managed[SYM].qty_open == 100
    assert ledger.pyramid_add_markers[SYM] == marker


def test_malformed_odno_execution_keeps_marker_fail_closed():
    managed = {SYM: _armed_position()}
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=50, price=71500.0, expected_pyramid_count=1,
        orig_qty_open=100, orig_entry_price=70000.0,
        trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
        broker_order_no="0000117057", org_no="91252",
    )
    ledger = LoopLedger(pyramid_add_markers={SYM: marker})

    class _MalformedClient:
        def get_order_execution(self, *_args):
            raise OrderExecutionParseError("missing rmn_qty")

    _reconcile_scale_in_markers(managed, ledger, (), client=_MalformedClient())

    assert managed[SYM].qty_open == 100
    assert ledger.pyramid_add_markers[SYM] == marker


def test_cumulative_order_vwap_is_not_reused_as_incremental_fill_price():
    managed = {SYM: _armed_position()}
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=50, price=71500.0, expected_pyramid_count=1,
        orig_qty_open=100, orig_entry_price=70000.0,
        trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
        broker_order_no="0000117057", org_no="91252",
    )
    ledger = LoopLedger(pyramid_add_markers={SYM: marker})

    class _ExecutionClient:
        execution = OrderExecution("0000117057", 50, 20, 30, 71000.0, False)

        def get_order_execution(self, *_args):
            return self.execution

    client = _ExecutionClient()
    _reconcile_scale_in_markers(managed, ledger, (), client=client)
    assert managed[SYM].entry_price == pytest.approx((100 * 70000 + 20 * 71000) / 120)

    client.execution = OrderExecution("0000117057", 50, 50, 0, 71500.0, False)
    _reconcile_scale_in_markers(managed, ledger, (), client=client)

    assert managed[SYM].qty_open == 150
    assert managed[SYM].entry_price == pytest.approx((100 * 70000 + 50 * 71500) / 150)
    assert SYM not in ledger.pyramid_add_markers


def test_exact_strategy_lookup_never_falls_back_to_wrong_same_symbol_setup():
    position = replace(_armed_position(), strategy_id="setup-a")
    managed = {make_position_key(SYM, "setup-a"): position}

    assert _position_for_setup(managed, SYM, "setup-b") is None


def test_unresolved_scale_in_blocks_opposite_sell_and_surfaces_halt(tmp_path):
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=68000.0
    )
    managed = {SYM: _armed_position(current_stop=69000.0)}
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=50, price=71500.0, expected_pyramid_count=1,
        orig_qty_open=100, trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
        broker_order_no="0000117057", org_no="91252",
    )
    alerts: list[str] = []
    ledger = LoopLedger(pyramid_add_markers={SYM: marker})
    report = order_tick(
        runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY,
        ledger=ledger, alert=alerts.append,
    )

    assert report.exit_submissions[SYM].action == "defer_working_buy"
    assert report.exits_submitted == 0
    assert SYM in report.blocked_symbols
    assert ledger.pyramid_add_markers[SYM].cancel_requested is True
    assert any("cancel accepted" in message for message in alerts)
    assert any("CRITICAL HALT" in message for message in alerts)


# ============================ B-F. gates (no submit) ============================


def test_add_blocked_by_kill_switch(tmp_path):
    """B: kill_switch active -> ADD 미제출(신규 노출 금지 = 진입과 동급). EXIT 은 kill 무관이나 ADD 는 다르다."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    managed = {SYM: _armed_position()}
    report = order_tick(runtime, rt, managed, account_equity=_EQ,
                        kill_switch_active=True, now=_FRI_MIDDAY)
    assert report.adds_submitted == 0
    assert report.pyramid_add_submissions[SYM].action == "no_submit"
    assert report.pyramid_add_submissions[SYM].reason == "kill_switch_active"
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]


def test_add_blocked_when_session_closed(tmp_path):
    """D: 세션 닫힘(주말) -> ADD 미제출(닫힌 시장 진입 금지). EXIT 은 세션 무관이나 ADD 는 게이트."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    managed = {SYM: _armed_position()}
    report = order_tick(runtime, rt, managed, account_equity=_EQ, now=_SAT_MIDDAY)
    assert report.session_open is False
    assert report.adds_submitted == 0
    assert report.pyramid_add_submissions[SYM].reason == "session_closed"


def test_add_blocked_by_gross_cap(tmp_path):
    """C: 이번 add notional 을 더한 projected gross 가 cap(100%) 초과 -> 미제출(shadow 게이트 동형)."""
    # equity 700만 -> 보유 100주@70000 = 700만 = 100% 이미. add(50@71500) 더하면 초과.
    small_eq = 7_000_000.0
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0,
                            equity=small_eq)
    managed = {SYM: _armed_position()}
    report = order_tick(runtime, rt, managed, account_equity=small_eq, now=_FRI_MIDDAY)
    assert report.adds_submitted == 0
    assert report.pyramid_add_submissions[SYM].action == "no_submit"
    assert report.pyramid_add_submissions[SYM].reason.startswith("gross_cap:")


def test_add_rechecks_temporary_committed_heat_before_submit(tmp_path):
    """Until fill confirmation raises the stop, pending add shares consume risk at current_stop."""
    runtime, rt, _, _ = _rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0
    )
    class _DenySink:
        def __init__(self):
            self.records = []

        def record(self, record):
            self.records.append(record)

    deny = _DenySink()
    rt = replace(
        rt,
        risk_engine=RiskEngine(RiskParams(portfolio_heat_limit_pct=0.20)),
        deny_ledger=deny,
    )
    managed = {SYM: _armed_position()}
    ledger = LoopLedger()
    report = order_tick(
        runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY, ledger=ledger
    )
    row = report.pyramid_add_submissions[SYM]
    assert row.submitted is False
    assert row.reason.startswith("portfolio_heat:")
    assert SYM not in ledger.pyramid_add_markers
    assert len(deny.records) == 1
    assert deny.records[0].hard_block == "PORTFOLIO_HEAT"


def test_add_blocked_by_daily_loss_breach(tmp_path):
    """C: 일일 손실 한도 위반 -> ADD 미제출(shadow ``_entry_risk_gate_blocked`` daily-loss 동형)."""
    # 큰 미실현 손실: 보유 100@70000, 현재가 50000(가격 = -20000/share)이나 stop 아래라 FULL_EXIT 가 먼저.
    # daily-loss 를 격리하려면 manage 가 ADD 를 내되 daily breach 여야 함 — ADD 는 신고가 필요.
    # 대신: anchor 를 seed 해 daily_pnl 이 이미 breach 인 상태에서 ADD 신고가. 별 포지션이 손실.
    other = "000660"
    runtime, rt, _, _ = _rt(
        tmp_path,
        rows=[_balance_row(SYM, 100, 70000.0), _balance_row(other, 100, 100000.0)],
        price=71500.0,
    )
    # daily-loss 앵커 = 1억, other 포지션이 크게 손실(mark 50000 vs entry 100000 -> -500만 = -5% < -2%).
    ledger = LoopLedger()
    ledger.session_anchor_equity_krw = 100_000_000.0
    ledger.session_anchor_date = "2026-05-29"
    other_pos = Position(
        run_id="paper-20260530T0600Z-ab12", symbol=other, entry_price=100000.0,
        initial_stop=40000.0, per_share_risk=60000.0, qty_initial=100, qty_open=100,
        current_stop=40000.0, high_water_price=100000.0, state=PositionState.INITIAL_RISK,
    )
    managed = {SYM: _armed_position(), other: other_pos}
    # other 종목만 낮은 가격을 받게 별도 price 는 어렵다 — 대신 SYM 71500, other 는 snapshot 71500 이 되면
    # other 미실현이 손실이 아님. daily-loss 를 확실히 만들려면 other mark 를 낮춰야 한다. price_box 공유라
    # 단일가. 그래서 이 테스트는 daily_loss_breached 플래그를 직접 주입해 게이트만 검증한다.
    report = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger,
                        daily_pnl_pct=-5.0, now=_FRI_MIDDAY)
    # daily_pnl_pct=-5% 주입 → _compute_mtm 이 daily_loss_breached True → ADD 게이트 차단.
    assert report.daily_loss_breached is True
    assert report.pyramid_add_submissions[SYM].action == "no_submit"
    assert report.pyramid_add_submissions[SYM].reason == "daily_loss_breached"
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]


def test_add_blocked_by_working_sell(tmp_path):
    """E: 심볼에 working SELL(보호청산 in-flight) -> ADD 미제출(SELL↔growing-BUY 공존 금지)."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    # 먼저 working SELL 을 seed(진입과 무관한 보호 SELL 시뮬).
    rt.observe.osm.register(order_id="sell-1", run_id=runtime.run_id, symbol=SYM,
                            side=Side.SELL, order_type=OrderType.MARKET, order_qty=100)
    rt.observe.osm.submit("sell-1")
    rt.observe.osm.acknowledge("sell-1")
    rt.sidecar.register_intent(order_id="sell-1", symbol=SYM, side=Side.SELL,
                              qty_at_submit=100, created_at_utc=NOW, decision=None,
                              position_qty_at_submit=100)
    managed = {SYM: _armed_position()}
    report = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY)
    assert report.adds_submitted == 0
    assert report.pyramid_add_submissions[SYM].reason == "working_order_on_symbol"
    # no NEW buy order beyond the seeded sell
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]


# ============================ submit failure ============================


def test_add_submit_error_does_not_grow_position(tmp_path):
    """submit_error: 브로커 제출이 raise -> 포지션 grow 안 함(계좌 무변 → phantom 스탑 0). 원 포지션 그대로."""
    reject = {"rt_cd": "1", "msg_cd": "40610000", "msg1": "주문이 거부되었습니다"}
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0,
                            order_response=reject)
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    managed = {SYM: pos}
    report = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI_MIDDAY)
    assert report.adds_submitted == 0
    assert report.pyramid_add_submissions[SYM].action == "submit_error"
    assert managed[SYM] is pos  # NOT grown (no phantom stop on unheld shares)
    assert managed[SYM].qty_open == 100 and managed[SYM].pyramid_count == 0


# ============================ raise-only ============================


def test_grow_helper_never_lowers_stop():
    """raise-only: 극단 케이스에서도 _grow_pyramid_position 은 stop 을 절대 내리지 않는다. current_stop 이
    이미 높으면(트레일 러너) new_stop 후보가 낮아도 raise_only 로 current 유지."""
    # current_stop=70400 (이미 breakeven 위) → pyramid 후보 69833 < 70400 → clamp 70400 유지.
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=70400.0)
    grown = _grow_pyramid_position(pos, add_qty=50, price=71500.0)
    assert grown is not None
    assert grown.current_stop == 70400.0  # NEVER lowered (raise-only clamp)
    assert grown.current_stop >= pos.current_stop
    assert grown.qty_open == 150


def test_grow_helper_1r_preserved_and_raises_stop():
    """1R 불변 + stop 상향: 100@70000/stop69000(1R=100000) + 50@71500 -> avg 70500·new_stop 69833.33·
    총리스크 정확 1R. shadow ``_apply_pyramid_add`` 와 동일 수치."""
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    grown = _grow_pyramid_position(pos, add_qty=50, price=71500.0)
    assert grown is not None
    assert grown.qty_open == 150
    assert grown.entry_price == pytest.approx(70500.0)
    assert grown.current_stop == pytest.approx(69833.333333, abs=1e-3)
    assert grown.qty_open * (grown.entry_price - grown.current_stop) == pytest.approx(100000.0)
    assert grown.total_1r_frozen == pytest.approx(100000.0)  # 첫 add 에서 원 진입 파생 동결


def test_grow_helper_returns_none_when_stop_above_new_avg():
    """psr<=0 방어: current_stop 이 신규 평단 이상이면(트레일 러너가 평단 위로 스탑) None(grow 안 함·honest)."""
    # current_stop=72000 > new_avg(70500) -> new_avg <= current_stop -> None.
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=72000.0, high=72500.0)
    grown = _grow_pyramid_position(pos, add_qty=50, price=71500.0)
    assert grown is None


# ============================ crash-window re-adoption ============================
# 관측가 즉시 grow → persist 되는 것은 GROWN 포지션(150). boot 잔고 vs 이 grown 포지션으로 재조정.


def test_crash_window_add_persisted_and_filled_re_adopts_grown(tmp_path):
    """K: add BUY 제출 + 관측가 grow(150) + persist 후, add 가 실제 체결돼 잔고 150. 크래시 후 boot 잔고
    (150) == grown 포지션 qty_open(150) -> re_adopt(grown 포지션 그대로 재개·pyramid stop 보존). 정확 흡수.
    ADD 틱엔 잔고 100(add 미반영)이라 naked 0 → 게이트 통과 → grow."""
    holdings_box = {"rows": [_balance_row(SYM, 100, 70000.0)]}
    price_box = {"price": 71500.0}
    http = httpx.Client(transport=_router(holdings_box=holdings_box, price_box=price_box, equity=_EQ))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(runtime, manage_params=ManageParams(pyramid_conviction_gated=False))
    ledger = LoopLedger()
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    # add tick: balance 100 (add not yet reflected) -> ACK only, Position remains 100 + marker.
    order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY)
    assert managed[SYM].qty_open == 100 and SYM in ledger.pyramid_add_markers
    holdings_box["rows"] = [_balance_row(SYM, 150, 70500.0)]
    order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY)
    grown = managed[SYM]
    assert grown.qty_open == 150  # broker balance confirmed before grow
    rt.position_store.save(RuntimeState(positions={SYM: grown}, declared_external=frozenset()))

    # crash + boot: balance 150 == grown position qty -> clean re_adopt (pyramid stop preserved).
    boot = boot_rehydrate_or_halt(
        rt, holdings=(Holding(symbol=SYM, qty=150, avg_price=70500.0, current_price=71500.0),)
    )
    assert SYM in boot.managed and SYM not in boot.blocked_symbols
    assert boot.managed[SYM].qty_open == 150 and boot.managed[SYM].pyramid_count == 1
    assert boot.managed[SYM].current_stop == pytest.approx(69833.333333, abs=1e-3)


def test_crash_window_add_persisted_but_unfilled_clamps_to_balance(tmp_path):
    """J: add BUY 제출 + 관측가 grow(150) + persist 후 add 가 아직 미체결(잔고 100). 크래시 후 boot 잔고
    (100) < grown 포지션 qty(150) -> clamp_and_block(잔고 100 으로 재입양·재무장·나머지 표면화 = fail-safe·
    실제 보유분만 보호). 원 포지션은 잃지 않는다(잔고만큼 재무장)."""
    _, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    grown = _grow_pyramid_position(
        _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0),
        add_qty=50, price=71500.0,
    )
    assert grown is not None and grown.qty_open == 150
    rt.position_store.save(RuntimeState(positions={SYM: grown}, declared_external=frozenset()))

    # crash + boot: balance 100 (add unfilled) < grown 150 -> clamp to 100 (re-adopt, protected).
    boot = boot_rehydrate_or_halt(
        rt, holdings=(Holding(symbol=SYM, qty=100, avg_price=70000.0, current_price=71500.0),)
    )
    assert SYM in boot.managed  # clamped re-adoption (NOT dropped)
    assert boot.managed[SYM].qty_open == 100  # clamped to the live balance
    assert SYM in boot.blocked_symbols  # blocked + surfaced (fail-safe, operator triage)


# ============================ S2: pre-grow 크래시 double-buy 폐쇄 (멱등 마커) ============================
# _submit_pyramid_add 는 broker 콜 前 PyramidAddMarker 를 기록하고 persist_state 로 즉시 durable 화한다.
# grow 적용 시 해소(end-of-tick save 가 grown+해소 동반). boot 은 마커+잔고 대조로 회복/차단/만료 처분.


def _persist_closure(rt, managed, ledger):
    """run_order_loop 의 _persist_state 클로저 미러(테스트 하니스)."""
    def _persist() -> None:
        rt.position_store.save(RuntimeState(
            positions=dict(managed), declared_external=frozenset(),
            open_buys=dict(ledger.open_buys),
            pyramid_add_markers=dict(ledger.pyramid_add_markers),
        ))
    return _persist


def _fresh_rt(tmp_path, *, rows, price, nonce):
    holdings_box = {"rows": list(rows)}
    price_box = {"price": price}
    http = httpx.Client(transport=_router(holdings_box=holdings_box, price_box=price_box, equity=_EQ))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce=nonce, http=http)
    return runtime, build_order_runtime(runtime, manage_params=ManageParams(pyramid_conviction_gated=False))


def test_pre_grow_crash_marker_blocks_second_add(tmp_path):
    """S2 회귀(검수 CONFIRMED — TDD red 재현: 수정 前 tick2 가 add 를 1건 더 제출): tick1 이 add BUY 를
    제출하면 broker 콜 前 마커가 durable(persist_state). in-memory grow 前 크래시(=end-of-tick save 미도달·
    in-memory 폐기) → durable = (원 포지션 100, 마커) → boot: 마커 생존 → 신고가 틱에서 manage() 가 ADD 를
    재제안해도 게이트 add_marker_pending 이 2번째 add 를 차단(첫 add 가 broker 에 살아있어도 이중 매수 0)."""
    runtime, rt = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="ab12")
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    r1 = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY,
                    persist_state=_persist_closure(rt, managed, ledger))
    assert r1.adds_submitted == 1
    # 크래시 시뮬: end-of-tick save 없음·in-memory 폐기. durable = mid-tick save(broker 콜 前) 스냅샷.
    st = rt.position_store.load()
    assert st.positions[SYM].qty_open == 100 and st.positions[SYM].pyramid_count == 0  # pre-grow
    assert SYM in st.pyramid_add_markers  # 마커는 broker 콜 前 durable — S2 폐쇄의 핵심

    # 재부팅(fresh runtime/OSM·잔고 100 = 첫 add 미체결·주문은 broker 에 살아있을 수 있음).
    runtime2, rt2 = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="cd34")
    boot = boot_rehydrate_or_halt(
        rt2, holdings=(Holding(symbol=SYM, qty=100, avg_price=70000.0, current_price=71500.0),),
        now=_FRI_MIDDAY,
    )
    assert SYM in boot.pyramid_add_markers  # same-day 미체결 → 마커 생존(차단 유지)
    managed2 = dict(boot.managed)
    ledger2 = LoopLedger(open_buys=dict(boot.open_buys),
                         pyramid_add_markers=dict(boot.pyramid_add_markers))
    r2 = order_tick(runtime2, rt2, managed2, account_equity=_EQ, ledger=ledger2, now=_FRI_MIDDAY)
    assert r2.manage_evals[SYM].action == PositionAction.ADD.value  # decider 는 재제안하지만
    assert r2.adds_submitted == 0                                    # 2번째 add 는 미제출(S2 폐쇄)
    assert r2.pyramid_add_submissions[SYM].reason == "add_marker_pending"
    assert managed2[SYM].qty_open == 100 and managed2[SYM].pyramid_count == 0  # 무변형


def test_boot_recovers_crash_window_add_fill(tmp_path):
    """S3 폐쇄(B2): 크래시-윈도우에 add 가 전량 체결(잔고 150 = orig+add). boot 이 마커의 add_qty·관측가로
    회복 grow — 정상 경로와 동일 수학(qty 150·count 1·stop 69833.33)·차단 해제·마커 해소."""
    runtime, rt = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="ab12")
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY,
               persist_state=_persist_closure(rt, managed, ledger))
    # 크래시 → durable = (orig, marker). 재부팅 시점엔 add 가 체결돼 잔고 150 @ blended 70500.
    _runtime2, rt2 = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 150, 70500.0)], price=71500.0, nonce="cd34")
    boot = boot_rehydrate_or_halt(
        rt2, holdings=(Holding(symbol=SYM, qty=150, avg_price=70500.0, current_price=71500.0),),
        now=_FRI_MIDDAY,
    )
    p = boot.managed[SYM]
    assert p.qty_open == 150 and p.pyramid_count == 1 and p.qty_added_total == 50
    assert p.current_stop == pytest.approx(69833.333333, abs=1e-3)  # 총-1R 재계산(정상 grow 동일)
    assert SYM not in boot.blocked_symbols       # surplus_block 아닌 회복(오인 0)
    assert SYM not in boot.pyramid_add_markers   # 마커 해소
    assert SYM in boot.pyramid_recovered         # 관측성


def test_boot_recovers_partial_pyramid_fill_and_keeps_remaining_marker(tmp_path):
    """A restart must protect an observed partial add instead of leaving the surplus unmodelled."""
    _runtime, rt = _fresh_rt(
        tmp_path, rows=[_balance_row(SYM, 120, 70250.0)], price=71500.0, nonce="ab12"
    )
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=50, price=71500.0, expected_pyramid_count=1,
        orig_qty_open=100, trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
        broker_order_no="0000117057", org_no="91252",
    )
    rt.position_store.save(RuntimeState(
        positions={SYM: pos}, declared_external=frozenset(),
        pyramid_add_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(
        rt,
        holdings=(Holding(symbol=SYM, qty=120, avg_price=70250.0, current_price=71500.0),),
        now=_FRI_MIDDAY,
    )
    assert boot.managed[SYM].qty_open == 120
    assert boot.managed[SYM].pyramid_count == 1
    assert SYM in boot.pyramid_add_markers
    assert SYM not in boot.pyramid_recovered  # marker remains until the remaining 30 are terminal


def test_second_reboot_does_not_drop_partial_marker_from_count_alone(tmp_path):
    """pyramid_count advances on first partial application; qty target still owns retirement."""
    _runtime, rt = _fresh_rt(
        tmp_path, rows=[_balance_row(SYM, 120, 70250.0)], price=71500.0, nonce="ab12"
    )
    partial = _grow_pyramid_position(_armed_position(), 20, 71500.0)
    assert partial is not None
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=50, price=71500.0, expected_pyramid_count=1,
        orig_qty_open=100, trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
        broker_order_no="0000117057", org_no="91252",
    )
    rt.position_store.save(RuntimeState(
        positions={SYM: partial}, declared_external=frozenset(),
        pyramid_add_markers={SYM: marker},
    ))

    boot = boot_rehydrate_or_halt(
        rt, holdings=(Holding(SYM, 120, 70250.0, 70250.0),), now=_FRI_MIDDAY,
    )

    assert SYM in boot.pyramid_add_markers


def test_boot_marker_expires_next_trading_day(tmp_path):
    """B3 만료: 지난 거래일 마커 + 잔고 미성장(orig) = KR 일반주문 당일유효 → 첫 add 사망 확정 → 마커
    자동 해소(운영자 개입 0) → 신고가 틱에서 ADD 재발화 허용."""
    runtime, rt = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="ab12")
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY,
               persist_state=_persist_closure(rt, managed, ledger))  # 마커 durable(trading_date=금요일)
    # 다음 거래일 boot(달력상 토요일이지만 마커 date != 오늘 date 면 만료 — market_trading_date 비교).
    next_day = datetime(2026, 6, 1, 0, 30, tzinfo=UTC)  # 월요일 KST 09:30
    runtime2, rt2 = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="cd34")
    boot = boot_rehydrate_or_halt(
        rt2, holdings=(Holding(symbol=SYM, qty=100, avg_price=70000.0, current_price=71500.0),),
        now=next_day,
    )
    assert SYM not in boot.pyramid_add_markers  # day-order 만료 → 자동 해소
    managed2 = dict(boot.managed)
    ledger2 = LoopLedger(pyramid_add_markers=dict(boot.pyramid_add_markers))
    r2 = order_tick(runtime2, rt2, managed2, account_equity=_EQ, ledger=ledger2, now=_FRI_MIDDAY)
    assert r2.adds_submitted == 1  # 재발화 허용(신선한 add — 죽은 주문과 이중 아님)


def test_marker_lifecycle_normal_path(tmp_path):
    """정상 경로 마커 수명: mid-tick save = (orig, 마커) → grow 후 in-memory 해소 → end-of-tick save =
    (grown, 마커 없음) 원자 스왑. 어느 시점에 크래시해도 durable 은 회복 가능한 두 상태 중 하나."""
    runtime, rt = _fresh_rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="ab12")
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    persist = _persist_closure(rt, managed, ledger)
    order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY,
               persist_state=persist)
    # 단계 1(mid-tick save 가 durable): 원 포지션 + 마커.
    st_mid = rt.position_store.load()
    assert st_mid.positions[SYM].qty_open == 100 and SYM in st_mid.pyramid_add_markers
    m = st_mid.pyramid_add_markers[SYM]
    assert m.add_qty == 50 and m.orig_qty_open == 100 and m.expected_pyramid_count == 1
    assert m.price == pytest.approx(71500.0) and m.trading_date == "2026-05-29"
    # ACK만으로는 grow/해소하지 않는다. balance fill truth를 적용한 뒤에만 해소한다.
    assert managed[SYM].qty_open == 100 and SYM in ledger.pyramid_add_markers
    _reconcile_scale_in_markers(
        managed, ledger,
        (Holding(symbol=SYM, qty=150, avg_price=70500.0, current_price=71500.0),),
        client=type("ExecutionClient", (), {"get_order_execution": lambda *_: OrderExecution(
            "0000117057", 50, 50, 0, 71500.0, False,
        )})(),
    )
    assert managed[SYM].qty_open == 150 and SYM not in ledger.pyramid_add_markers
    # 단계 2(end-of-tick save 시뮬): grown + 마커 없음(원자).
    persist()
    st_end = rt.position_store.load()
    assert st_end.positions[SYM].qty_open == 150 and st_end.positions[SYM].pyramid_count == 1
    assert SYM not in st_end.pyramid_add_markers


def test_submit_error_keeps_marker_and_blocks_refire(tmp_path):
    """submit_error: KIS 가 주문을 받았을 수 있다(never assumed flat) → 마커 유지 → 같은 런의 다음
    신고가 틱에서도 ADD 재발화 차단(add_marker_pending). 해소 = 다음 거래일 boot 만료 or 체결 시 회복."""
    reject = {"rt_cd": "1", "msg_cd": "40610000", "msg1": "주문이 거부되었습니다"}
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0,
                            order_response=reject)
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    r1 = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY)
    assert r1.pyramid_add_submissions[SYM].action == "submit_error"
    assert SYM in ledger.pyramid_add_markers  # 유지(운명 미확정)
    r2 = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY)
    assert r2.adds_submitted == 0
    assert r2.pyramid_add_submissions[SYM].reason == "add_marker_pending"  # 재발화 차단


def test_marker_persist_failure_aborts_submit(tmp_path):
    """persist 실패 = durable 증거 없음 → 브로커 주문 금지(fail-safe). 마커 롤백·포지션 무변·미제출."""
    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    managed = {SYM: pos}
    ledger = LoopLedger()

    def _bad_persist() -> None:
        raise OSError("disk full")

    report = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger, now=_FRI_MIDDAY,
                        persist_state=_bad_persist)
    assert report.adds_submitted == 0
    assert report.pyramid_add_submissions[SYM].reason == "marker_persist_failed"
    assert SYM not in ledger.pyramid_add_markers  # 롤백(미제출이라 안전)
    assert managed[SYM] is pos  # 무변형


# ============================ exit preempts add (defense-in-depth) ============================


def test_news_invalidation_exit_preempts_add(tmp_path):
    """방어: manage() 가 ADD 를 낼 new-high 틱에 악재공시(news_invalidation)가 발화하면 청산 SELL 이 나가고
    ADD 는 취소된다(성장 안 함). 청산과 add 가 같은 틱에 공존하면 회계가 꼬인다 — 청산 우선(불타기 금지)."""
    from tests.unit.test_live_news_invalidation import _malaise_assessment, _monitor

    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    pos = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    managed = {SYM: pos}
    report = order_tick(
        runtime, rt, managed, account_equity=_EQ,
        news_monitor=_monitor(_malaise_assessment()), now=_FRI_MIDDAY,
    )
    # the news exit fired (SELL submitted), the ADD was cancelled (no submit, no grow).
    assert report.exits_submitted == 1
    assert report.exit_submissions[SYM].reason == "news_invalidation"
    assert report.adds_submitted == 0
    assert SYM not in report.pyramid_add_submissions  # ADD intent cancelled
    assert managed[SYM].qty_open == 100 and managed[SYM].pyramid_count == 0  # NOT grown


# ============================ backward-compat ============================


def test_pyramid_adds_none_is_legacy_noop(tmp_path):
    """구 호출부/테스트(pyramid_adds 미주입)에서 _manage_position 은 구 no-op(ADD 제안 로그만·제출 없음).
    order_tick 은 항상 주입하므로 이 경로는 _manage_position 직접 호출 시에만."""
    from stockbot.app.runtime.order_loop import _manage_position
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    runtime, rt, _, _ = _rt(tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0)
    pos = _armed_position()
    managed = {SYM: pos}
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=71500.0, bid=71450.0, ask=71550.0,
                         volume=1000000.0)
    eval_row, exit_sub = _manage_position(
        runtime, rt, managed, pos, snap,
        sell_qty_at_submit=100, has_working_sell=False, has_working_buy=False,
        pyramid_adds=None,  # legacy
    )
    assert eval_row.action == PositionAction.ADD.value
    assert exit_sub is None
    assert managed[SYM] is pos  # unchanged (legacy no-op)


# ============ STR-4: 피라미딩 arm 시 미체결 사다리 leg 전량 회수 (`STRATEGY.md` §7-1) ============
def _persist_closure_with_ladder(rt, managed, ledger):
    """run_order_loop 의 _persist_state 미러 + 사다리 트리거까지 영속(회수의 durable 증거 확인용)."""
    def _persist() -> None:
        rt.position_store.save(RuntimeState(
            positions=dict(managed), declared_external=frozenset(),
            open_buys=dict(ledger.open_buys),
            pyramid_add_markers=dict(ledger.pyramid_add_markers),
            ladder_triggers=dict(ledger.ladder_triggers),
        ))
    return _persist


def test_pyramid_add_reaps_unfilled_ladder_leg_before_submitting(tmp_path):
    """ADD 제출 前에 그 setup 의 armed leg2 가 회수되고, 회수는 멱등 마커와 **같은 persist** 로 durable.

    근거(`STRATEGY.md` §7-1): 하단 rung 잔여 리스크와 상단 추가 리스크가 동시에 커밋되면 계획 총
    리스크가 1R 을 넘는다. mid-tick durable 상태(= broker 콜 직전 스냅샷)에서 마커는 있고 트리거는
    없음을 확인하면 "회수 → 제출" 순서가 증명된다(틱 후반 사다리 페이즈의 disarm 과 혼동 불가).
    """
    runtime, rt = _fresh_rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="cd34"
    )
    position = _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)
    managed = {SYM: position}
    ledger = LoopLedger()
    trig_key = make_position_key(SYM, "S04_swing_breakout")
    ledger.ladder_triggers[trig_key] = LadderTrigger(
        symbol=SYM, leg1_price=70000.0, leg2_price=69500.0, leg2_qty=30,
        plan_stop=69000.0, strategy_id="S04_swing_breakout", support_level=69500.0,
        zone_hi=70000.0, zone_lo=69500.0, trading_date="2026-05-29",
        run_id=runtime.run_id, created_at_utc=NOW,
    )
    persist = _persist_closure_with_ladder(rt, managed, ledger)
    report = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger,
                        now=_FRI_MIDDAY, persist_state=persist)

    assert report.pyramid_add_submissions[SYM].submitted is True
    mid = rt.position_store.load()
    assert SYM in mid.pyramid_add_markers, "ADD 멱등 마커가 durable 하지 않다"
    assert mid.ladder_triggers == {}, (
        "피라미딩 ADD 제출 시점에 미체결 사다리 leg 가 durable 하게 남았다(총 리스크 > 1R)"
    )
    assert ledger.ladder_triggers == {}


def test_gated_pyramid_add_keeps_the_unfilled_ladder_leg(tmp_path):
    """게이트에 막힌 ADD 는 계획을 취소하지 않는다(무근거 계획 파괴 금지 — kill 로 재현)."""
    runtime, rt = _fresh_rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="ef56"
    )
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    trig_key = make_position_key(SYM, "S04_swing_breakout")
    trigger = LadderTrigger(
        symbol=SYM, leg1_price=70000.0, leg2_price=69500.0, leg2_qty=30,
        plan_stop=69000.0, strategy_id="S04_swing_breakout", support_level=69500.0,
        zone_hi=70000.0, zone_lo=69500.0, trading_date="2026-05-29",
        run_id=runtime.run_id, created_at_utc=NOW,
    )
    ledger.ladder_triggers[trig_key] = trigger
    report = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger,
                        kill_switch_active=True, now=_FRI_MIDDAY)
    assert report.pyramid_add_submissions[SYM].reason == "kill_switch_active"
    # 이 트리거를 실제로 치운 주체는 **사다리 페이즈**(position state != INITIAL_RISK → disarm ②)이고
    # 피라미딩 회수가 아니다 — 피라미딩 회수가 먼저 돌았다면 사다리 페이즈는 볼 트리거가 없어
    # 이 행 자체가 없다. 즉 게이트에 막힌 ADD 는 계획을 건드리지 않았다.
    assert report.ladder_submissions[SYM].action == "reap"
    assert report.ladder_submissions[SYM].reason == "state_advanced_tp"


def test_marker_persist_failure_restores_the_reaped_ladder_leg(tmp_path):
    """persist 실패로 ADD 를 포기하면 **회수한 사다리 leg 도 되돌린다**(원자성).

    구 거동은 회수(ledger.ladder_triggers del)를 마커 기록 前에 해놓고 persist 실패 분기에서 마커만
    롤백했다 — 브로커 콜은 나가지 않았는데 계획된 하단 rung 만 조용히 증발(부분 적용).
    """
    runtime, rt = _fresh_rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="9a1b"
    )
    managed = {SYM: _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0)}
    ledger = LoopLedger()
    trig_key = make_position_key(SYM, "S04_swing_breakout")
    trigger = LadderTrigger(
        symbol=SYM, leg1_price=70000.0, leg2_price=69500.0, leg2_qty=30,
        plan_stop=69000.0, strategy_id="S04_swing_breakout", support_level=69500.0,
        zone_hi=70000.0, zone_lo=69500.0, trading_date="2026-05-29",
        run_id=runtime.run_id, created_at_utc=NOW,
    )
    ledger.ladder_triggers[trig_key] = trigger

    def _bad_persist() -> None:
        raise OSError("disk full")

    report = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger,
                        now=_FRI_MIDDAY, persist_state=_bad_persist)
    assert report.pyramid_add_submissions[SYM].reason == "marker_persist_failed"
    assert SYM not in ledger.pyramid_add_markers
    # 복원의 증거: 틱 후반 사다리 페이즈가 **이 트리거를 봤다**(복원 안 됐으면 볼 트리거가 없어
    # ladder_submissions 행 자체가 없다). 그 페이즈의 disarm 은 position state 진행에 따른 별건이다.
    assert report.ladder_submissions[SYM].action == "reap"
    assert report.ladder_submissions[SYM].reason == "state_advanced_tp"
    assert report.ladder_submissions[SYM].qty == trigger.leg2_qty


def test_pyramid_reap_is_scoped_to_the_target_setup(tmp_path):
    """intent.strategy_id 가 비어도 회수는 **대상 포지션의 setup** 으로 한정된다.

    구 거동은 그 경우 같은 심볼의 타 setup 사다리까지 지웠다(공존 setup 은 각자 1R 예산을 가진다).
    """
    runtime, rt = _fresh_rt(
        tmp_path, rows=[_balance_row(SYM, 100, 70000.0)], price=71500.0, nonce="9c2d"
    )
    position = replace(
        _armed_position(qty=100, entry=70000.0, stop=69000.0, current_stop=69000.0),
        strategy_id="S04_swing_breakout",
    )
    managed = {make_position_key(SYM, "S04_swing_breakout"): position}
    ledger = LoopLedger()
    mine = make_position_key(SYM, "S04_swing_breakout")
    other = make_position_key(SYM, "S05_swing_pullback")

    def _trig(sid: str) -> LadderTrigger:
        return LadderTrigger(
            symbol=SYM, leg1_price=70000.0, leg2_price=69500.0, leg2_qty=30,
            plan_stop=69000.0, strategy_id=sid, support_level=69500.0,
            zone_hi=70000.0, zone_lo=69500.0, trading_date="2026-05-29",
            run_id=runtime.run_id, created_at_utc=NOW,
        )

    ledger.ladder_triggers[mine] = _trig("S04_swing_breakout")
    other_trigger = _trig("S05_swing_pullback")
    ledger.ladder_triggers[other] = other_trigger
    persist = _persist_closure_with_ladder(rt, managed, ledger)
    report = order_tick(runtime, rt, managed, account_equity=_EQ, ledger=ledger,
                        now=_FRI_MIDDAY, persist_state=persist)

    assert report.pyramid_add_submissions[SYM].submitted is True
    mid = rt.position_store.load()
    assert mine not in mid.ladder_triggers          # 내 setup leg 만 회수
    assert mid.ladder_triggers[other] == other_trigger  # 타 setup 계획 보존
