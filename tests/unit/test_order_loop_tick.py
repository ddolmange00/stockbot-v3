"""Tests for the order-loop per-tick cycle (order_tick) + driver (Phase 5D-2b-3, S4b/S6).

Drives order_tick / run_order_loop against the same MockTransport KIS paper endpoints the
observe loop uses (token / balance / price / orderbook / order-cash), with ENABLE_TRADING=true
so the gated OrderRuntime constructs. Covers the tick STRUCTURE: the read path, the synthetic-
stop manage step (now EXECUTING — a stop hit submits a deferred SELL, S6), the continuous-session
entry gate, kill/blocked/external gating, and the driver's per-tick kill-switch re-read +
clean-return-under-supervise. The entry-submission path is covered in test_order_loop_entry.py
and the exit / naked / MTM paths in test_order_loop_exit.py; live data stays structural-0 (the
default NullIndicatorFeed never activates, so no entry submits and no position exists to exit).
"""
from __future__ import annotations

from dataclasses import replace as _dc_replace
from datetime import UTC, datetime, timedelta

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_scheduler import ObserveScheduler, SchedulerParams, Tier
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    OrderLoopHalt,
    _detect_transitions,
    _make_alert,
    _resolve_kill_switch_path,
    _state_label,
    boot_rehydrate_or_halt,
    build_order_runtime,
    main,
    order_tick,
    run_order_loop,
    run_supervised_order_loop,
)
from stockbot.app.runtime.supervisor import supervise
from stockbot.entry.conviction import ConvictionParams
from stockbot.execution.brokers.kis_order_client import OrderGateError
from stockbot.position.keys import make_position_key
from stockbot.position.models import ManageParams, Position, PositionAction, PositionState
from stockbot.position.position_store import OpenBuyIntent, RuntimeState
from stockbot.risk.trading_arm import arm_for_minutes
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.kis.order_records import Holding
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.policy_lineage import PolicyLineage

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"
BINGGRAE = "005180"

# 2026-05-29 is a Friday; 14:00 KST = 05:00 UTC -> inside the continuous session.
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
# 2026-05-30 is a Saturday -> outside any session.
_SAT_MIDDAY = datetime(2026, 5, 30, 5, 0, tzinfo=UTC)



# C1b conviction intent 게이트 직교화: 이 파일은 관측/틱 **역학**을 검증한다(등급 정책 아님) — 기본
# 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. A 컷을 최소 가능 점수(-1)까지 내려 전 후보 A등급
# (게이트 무발동) 고정. 게이트 검증 = test_conviction_intent_gate.py + test_order_loop_entry.py.
_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)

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
        "pdno": symbol,
        "hldg_qty": str(qty),
        "pchs_avg_pric": str(int(avg)),
        "prpr": str(int(avg)),
        "ord_psbl_qty": str(qty),
    }


def _settings(tmp_path, *, enable_trading: str = "true") -> Settings:
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL, "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",  # S4 E2 LIVE-only
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
            "ENABLE_TRADING": enable_trading,
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        },
        "test",
    )


# A clean KIS order-cash ack (ODNO + KRX_FWDG_ORD_ORGNO present), used by the S6 exit SELL path.
_ACK = {
    "rt_cd": "0", "msg_cd": "APBK0013",
    "output": {"ODNO": "0000117057", "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"},
}


def _router(*, balance_rows=(), price: float | None = None,
            live_equity: float | None = None) -> httpx.MockTransport:
    """price: a single live price returned for every inquire-price (None -> empty output =
    no snapshot). Tests drive one symbol's price at a time, mirroring the observe harness.

    ``live_equity`` -> output2 ``tot_evlu_amt`` (총평가금액). None (default) returns an EMPTY
    output2 = no live equity summary (live_equity=None): the injected ``account_equity`` is then
    authoritative AND, when positive, is treated as a STALE fallback (equity_source_stale=True).
    A drawdown/HWM test that wants its positive equity TRUSTED must pass live_equity so the loop
    sees a real balance feed (a real paper account always returns tot_evlu_amt)."""
    balance_summary = (
        []
        if live_equity is None
        else [{"tot_evlu_amt": str(int(live_equity)), "dnca_tot_amt": str(int(live_equity))}]
    )

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(
                200, json={"rt_cd": "0", "output1": list(balance_rows), "output2": balance_summary}
            )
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
        if "order-cash" in path:  # S6 exit SELL submission
            return httpx.Response(200, json=_ACK)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _rt(tmp_path, *, balance_rows=(), price=None, enable_trading="true", live_equity=None,
        manage_params=None):
    http = httpx.Client(
        transport=_router(balance_rows=balance_rows, price=price, live_equity=live_equity)
    )
    runtime = build_live_runtime(
        _settings(tmp_path, enable_trading=enable_trading),
        now_iso=NOW, nonce="ab12", http=http,
    )
    return runtime, build_order_runtime(
        runtime, conviction_params=_C1B_GRADE_A, manage_params=manage_params
    )


def _h(symbol: str, qty: int, avg: float = 70000.0) -> Holding:
    return Holding(symbol=symbol, qty=qty, avg_price=avg, current_price=avg)


def _position(symbol="005930", qty=10, *, entry=70000.0, stop=69000.0) -> Position:
    return Position(
        run_id="paper-20260530T0600Z-ab12",
        symbol=symbol,
        entry_price=entry,
        initial_stop=stop,
        per_share_risk=entry - stop,
        qty_initial=qty,
        qty_open=qty,
        current_stop=stop,
        high_water_price=entry,
        state=PositionState.INITIAL_RISK,
    )


def _candidate(symbol="000660", *, trigger_level=72000.0) -> CandidateItem:
    """SWING_BREAKOUT candidate: 트리거 레벨(prior_high)이 라이브 가격 아래면 watcher IMMEDIATE;
    above it leaves WATCH. rvol_confirm is the only activation gate (no live producer)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(prior_high=trigger_level, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


# --------------------------- read path + structural no-order ---------------------------


def test_tick_authenticates_and_submits_no_orders(tmp_path):
    runtime, rt = _rt(tmp_path)
    report = order_tick(runtime, rt, {}, now=_FRI_MIDDAY)
    assert report.auth_ok is True
    assert report.orders_submitted == 0
    assert report.run_id == runtime.run_id


def test_tick_external_holding_is_quarantined_from_entry(tmp_path):
    """A manually-held symbol (빙그레) classifies external and the entry gate blocks it."""
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row(BINGGRAE, 1, avg=72600.0)], price=72600.0
    )
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate(BINGGRAE)], now=_FRI_MIDDAY
    )
    assert BINGGRAE in report.ownership.external_symbols
    gate = report.gate_decisions[BINGGRAE]
    assert gate.allowed is False
    assert "external_position" in gate.reasons


def test_tick_quarantined_arg_blocks_entry(tmp_path):
    """A boot-declared quarantine holds even on a tick whose balance lacks the symbol."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    report = order_tick(
        runtime, rt, {},
        candidates=[_candidate(BINGGRAE)],
        quarantined=frozenset({BINGGRAE}),
        now=_FRI_MIDDAY,
    )
    gate = report.gate_decisions[BINGGRAE]
    assert gate.allowed is False
    assert "external_position" in gate.reasons


# --------------------------- F. synthetic-stop manage DRY-RUN ---------------------------


def test_manage_dry_run_hold_does_not_exit(tmp_path):
    # entry 70000, stop 69000 (R=1000), tp1 = 71000; 이 테스트의 intent = 중립 관리 틱이 exit 를 제출
    # 하지 않음(would_exit False·orders_submitted 0). 신규 동적 관리 feature 들이 중립 포지션에도 발화해
    # 순수 HOLD 를 깬다: ①arm_r=0.35(M-U9·bd0a596) → +0.5R 에서 BE arm=trail ②intraday_structure_raise
    # (P-RS·rescenario) → day_low 기반 structure 승격(indicator 캐시 의존 → 순서 의존적 rescenario).
    # 이 wiring 테스트는 그 feature 들 밖이라 끄고(각 feature 자체 테스트 소관) 결정적 HOLD 를 얻는다.
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0,
        manage_params=ManageParams(
            arm_r=0.9, rescenario_enabled=False, structure_lo_raise_enabled=False,
            winner_conviction_modulated=False,
        ),
    )
    managed = {"005930": _position("005930", 10)}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    ev = report.manage_evals["005930"]
    assert ev.priced is True
    assert ev.action == PositionAction.HOLD.value
    assert ev.would_exit is False
    assert report.orders_submitted == 0


def test_manage_stop_hit_submits_sell_deferred(tmp_path):
    """price <= stop -> FULL_EXIT -> S6 SUBMITS ONE market SELL, but the position is NOT mutated
    here: the fill is deferred (it lands via reconcile), so the position stays managed until
    _apply_exit_fills closes it. exits_submitted counts the SELL; orders_submitted (BUYs) stays 0."""
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row("005930", 10)], price=68000.0
    )
    pos = _position("005930", 10)  # stop 69000
    managed = {"005930": pos}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)

    ev = report.manage_evals["005930"]
    assert ev.action == PositionAction.FULL_EXIT.value
    assert ev.would_exit is True
    # S6: a SELL WAS submitted (deferred), but the position is unchanged until the fill lands.
    assert report.exits_submitted == 1
    assert report.exit_submissions["005930"].submitted is True
    assert report.exit_submissions["005930"].action == "full_exit"
    assert report.orders_submitted == 0  # no BUY
    assert managed["005930"] is pos       # NOT mutated (deferred close)
    assert "005930" in report.managed_symbols
    # the OSM now carries a working SELL on the symbol
    sells = [o for o in rt.observe.osm.all_orders() if o.symbol == "005930" and o.side.value == "sell"]
    assert len(sells) == 1 and not sells[0].is_terminal


def test_manage_unpriced_surfaces_protection_gap(tmp_path):
    """No snapshot -> the synthetic stop cannot be evaluated: priced=False, surfaced not hidden.
    A single transient gap (< the stale threshold) never escalates to a protective exit."""
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row("005930", 10)], price=None  # empty price output
    )
    managed = {"005930": _position("005930", 10)}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    ev = report.manage_evals["005930"]
    assert ev.priced is False
    assert ev.would_exit is False
    assert ev.reason == "unpriced_stale_1"   # one consecutive unpriced tick, surfaced
    assert report.exits_submitted == 0       # a single gap never auto-exits


# --------------------------- G. continuous-session entry gate ---------------------------


def test_session_gate_open_during_continuous_session(tmp_path):
    runtime, rt = _rt(tmp_path, price=72600.0)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], now=_FRI_MIDDAY
    )
    assert report.session_open is True


def test_session_gate_closed_outside_session_blocks_entry(tmp_path):
    """Weekend -> session closed -> the entry dry-run's gate is closed, would_trigger False."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate(trigger_level=72000.0)], now=_SAT_MIDDAY
    )
    assert report.session_open is False
    ev = report.entry_evals["000660"]
    assert ev.gate_allowed is False
    assert ev.would_trigger is False


def test_kill_switch_blocks_entry(tmp_path):
    runtime, rt = _rt(tmp_path, price=72600.0)
    report = order_tick(
        runtime, rt, {},
        candidates=[_candidate()],
        kill_switch_active=True,
        now=_FRI_MIDDAY,
    )
    gate = report.gate_decisions["000660"]
    assert gate.allowed is False
    assert "kill_switch_active" in gate.reasons


# --------------------------- H. entry submission STUB (dry-run only) ---------------------------


def test_entry_dry_run_recorded_with_no_order(tmp_path):
    """A priced candidate gets an entry dry-run row; the watcher fires IMMEDIATE on the live
    price, but no live RVOL producer -> not activated -> never would_trigger, and no order."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate(trigger_level=72000.0)], now=_FRI_MIDDAY
    )
    row = report.entry_evals["000660"]
    assert row.trigger_intent == "immediate"   # watcher fired on live price
    assert row.activated is False              # no rvol producer -> rvol_confirm unmet
    assert row.would_trigger is False
    assert report.orders_submitted == 0


def test_entry_dry_run_skipped_when_unpriced(tmp_path):
    runtime, rt = _rt(tmp_path, price=None)  # candidate has no usable snapshot
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], now=_FRI_MIDDAY
    )
    assert report.snapshots["000660"] is None
    assert "000660" not in report.entry_evals


# --------------------------- A3: cumulative drawdown breaker ---------------------------


def test_tick_cumulative_drawdown_breach_computes_and_alerts(tmp_path):
    # prior HWM 1억, 라이브 equity 91M = 9% 하락 >= 8% 한계 → DD 계산 + 운영자 alert(킬 자동 X).
    # live_equity=91M → 실 balance 피드(equity_source_stale=False)라 DD가 TRUSTED equity로 계산된다.
    runtime, rt = _rt(tmp_path, live_equity=91_000_000.0)
    ledger = LoopLedger(peak_equity_krw=100_000_000.0)
    alerts: list[str] = []
    report = order_tick(
        runtime, rt, {}, now=_FRI_MIDDAY, ledger=ledger,
        account_equity=91_000_000.0, alert=alerts.append,
    )
    assert report.peak_equity_krw == 100_000_000.0  # equity가 peak 아래 → HWM 불변
    assert report.cumulative_drawdown_pct == pytest.approx(9.0)
    assert any("CUMULATIVE DRAWDOWN" in a for a in alerts)
    assert ledger.cumulative_dd_alerted is True  # transition dedup 세팅


def test_tick_new_equity_high_advances_hwm_no_alert(tmp_path):
    # 라이브 equity가 직전 peak 위 → HWM 전진, DD 0, alert 없음. ledger 갱신(persist 대상).
    # live_equity=110M → 실 balance 피드(TRUSTED)라 HWM 전진이 stale 가드에 막히지 않는다.
    runtime, rt = _rt(tmp_path, live_equity=110_000_000.0)
    ledger = LoopLedger(peak_equity_krw=100_000_000.0)
    alerts: list[str] = []
    report = order_tick(
        runtime, rt, {}, now=_FRI_MIDDAY, ledger=ledger,
        account_equity=110_000_000.0, alert=alerts.append,
    )
    assert report.peak_equity_krw == 110_000_000.0  # HWM 전진
    assert report.cumulative_drawdown_pct == pytest.approx(0.0)
    assert ledger.peak_equity_krw == 110_000_000.0  # 영속용 ledger 갱신
    assert not any("CUMULATIVE DRAWDOWN" in a for a in alerts)


def test_tick_drawdown_inert_when_equity_unsourced(tmp_path):
    # equity 미상(account_equity<=0)이면 HWM 미전진 + DD 0(무날조) — daily-loss inert와 동형.
    runtime, rt = _rt(tmp_path)
    ledger = LoopLedger(peak_equity_krw=0.0)
    report = order_tick(runtime, rt, {}, now=_FRI_MIDDAY, ledger=ledger, account_equity=0.0)
    assert report.peak_equity_krw == 0.0
    assert report.cumulative_drawdown_pct == 0.0


def test_tick_non_finite_equity_does_not_poison_hwm(tmp_path):
    # 비유한 주입 equity(inf)는 HWM/DD를 오염시키지 않는다(math.isfinite 가드, Codex /codex-safety MINOR).
    runtime, rt = _rt(tmp_path)
    ledger = LoopLedger(peak_equity_krw=100_000_000.0)
    report = order_tick(
        runtime, rt, {}, now=_FRI_MIDDAY, ledger=ledger, account_equity=float("inf"),
    )
    assert ledger.peak_equity_krw == 100_000_000.0  # 오염 안 됨(저장돼도 다음 load fail-loud 회피)
    assert report.cumulative_drawdown_pct == 0.0


def test_tick_stale_equity_does_not_poison_hwm_then_recovers(tmp_path):
    # Codex /codex-safety MAJOR: equity_stale(live 소싱 실패 + 양수 fallback)일 때 stale 양수가 durable
    # HWM를 부풀리면, live가 더 낮은 실값으로 복구된 뒤 거짓 CUMULATIVE_DRAWDOWN이 durable하게 지속된다
    # (EQUITY_SOURCE_STALE 진입차단의 복구가 self-clearing 안 되는 구멍). 수정: stale면 HWM 미전진 + DD
    # inert; 복구 후엔 마지막 TRUSTED peak 대비 정상 DD로 재개. 미수정시 tick1이 HWM를 100M로 올려 tick2가
    # 50% DD로 차단됐을 것.
    ledger = LoopLedger(peak_equity_krw=50_000_000.0)  # 마지막 TRUSTED peak = 실계좌 50M
    # tick 1 — STALE: live 소싱 실패(live_equity=None) + 양수 inject 100M(예: --account-equity 오설정).
    runtime, rt = _rt(tmp_path, live_equity=None)
    r1 = order_tick(
        runtime, rt, {}, now=_FRI_MIDDAY, ledger=ledger, account_equity=100_000_000.0,
    )
    assert ledger.peak_equity_krw == 50_000_000.0  # stale 양수가 HWM 미오염(전진 차단)
    assert r1.cumulative_drawdown_pct == 0.0        # stale → DD inert(무날조)
    # tick 2 — RECOVERED: live 50M 실값. HWM 50M 그대로, DD 0 → 거짓 차단 없음(self-clearing).
    runtime2, rt2 = _rt(tmp_path, live_equity=50_000_000.0)
    alerts: list[str] = []
    r2 = order_tick(
        runtime2, rt2, {}, now=_FRI_MIDDAY, ledger=ledger,
        account_equity=50_000_000.0, alert=alerts.append,
    )
    assert ledger.peak_equity_krw == 50_000_000.0
    assert r2.cumulative_drawdown_pct == 0.0
    assert not any("CUMULATIVE DRAWDOWN" in a for a in alerts)  # 거짓 DD 차단 alert 없음


# --------------------------- redaction ---------------------------


def test_tick_redacted_has_no_secrets(tmp_path):
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0
    )
    report = order_tick(runtime, rt, {}, now=_FRI_MIDDAY)
    blob = repr(report.redacted())
    assert "s" * 180 not in blob   # no app secret
    assert "k" * 36 not in blob    # no app key
    assert ACCT not in blob        # no raw account number


# --------------------------- run_order_loop driver ---------------------------


def test_run_order_loop_bounded_and_no_orders(tmp_path):
    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    sleeps: list[float] = []
    reports = run_order_loop(
        runtime, rt, boot, max_ticks=3,
        sleep_fn=sleeps.append, now_fn=lambda: _FRI_MIDDAY,
    )
    assert len(reports) == 3
    assert sleeps == [5.0, 5.0]  # sleeps BETWEEN ticks, not after the last
    assert all(r.orders_submitted == 0 for r in reports)


def test_run_order_loop_threads_policy_lineage_into_journal(tmp_path, monkeypatch):
    import stockbot.app.runtime.order_loop as order_loop_module

    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    lineage = PolicyLineage(
        version="policy-v1-0123456789abcdef",
        config_hash="a" * 64,
        code_fingerprint="code-live",
        trial_id="trial-live",
        effective_at="2026-07-21T09:00:00+00:00",
    )
    captured = {}
    original = order_loop_module.TradeJournalSink

    def _capturing_sink(*args, **kwargs):
        captured["policy_lineage"] = kwargs.get("policy_lineage")
        return original(*args, **kwargs)

    monkeypatch.setattr(order_loop_module, "TradeJournalSink", _capturing_sink)

    run_order_loop(
        runtime, rt, boot, policy_lineage=lineage, max_ticks=1,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )

    assert captured["policy_lineage"] == lineage


def test_run_order_loop_stops_at_max_runtime_sec(tmp_path):
    """Wall-clock session stop (unattended daily scheduling): the loop ends once the budget elapses.

    mono_fn is consumed once for the start anchor, then TWICE per tick: tick_mono at the tick START
    (the adaptive-poll scheduler clock, P2-2) and a FRESH read at the post-tick budget check (so a
    long tick that itself crosses the budget stops immediately, not one tick late). With a 10s budget
    and an injected clock 0 (start) → [1 tick1-start, 5 tick1-end<10] → [6 tick2-start, 12 tick2-end>=10],
    the loop runs exactly 2 ticks then breaks (the check is AFTER the tick, so at least one always runs).
    """
    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    clock = iter([0.0, 1.0, 5.0, 6.0, 12.0, 99.0])
    reports = run_order_loop(
        runtime, rt, boot,
        max_runtime_sec=10.0,
        sleep_fn=lambda _: None,
        now_fn=lambda: _FRI_MIDDAY,
        mono_fn=lambda: next(clock),
    )
    assert len(reports) == 2


def test_run_order_loop_rereads_kill_switch_each_tick(tmp_path):
    """An externally-flipped kill switch is observed on the NEXT tick (read_active per tick)."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    ks = tmp_path / "kill_switch.json"
    ks.write_text('{"active": false}')

    def flip_on(_: float) -> None:
        ks.write_text('{"active": true}')

    reports = run_order_loop(
        runtime, rt, boot,
        candidates=[_candidate()],
        kill_switch_path=ks,
        max_ticks=2,
        sleep_fn=flip_on,
        now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].gate_decisions["000660"].allowed is True   # kill off
    assert reports[1].gate_decisions["000660"].allowed is False  # flipped mid-run
    assert "kill_switch_active" in reports[1].gate_decisions["000660"].reasons


def test_run_order_loop_auto_kill_on_daily_loss_breach(tmp_path):
    """R2-a: a daily-loss breach at tick 1 auto-trips the kill switch (env AUTO_KILL_ON_BREACH), so
    tick 2's read_active observes the file and freezes entries — the breach→activate→read round-trip."""
    import json
    runtime, rt = _rt(tmp_path, price=72600.0)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    ks = tmp_path / "kill_switch.json"  # missing = inactive at boot
    reports = run_order_loop(
        runtime, rt, boot,
        candidates=[_candidate()],
        kill_switch_path=ks,
        auto_kill_on_breach=True,
        account_equity=0.0, daily_pnl_pct=-3.0,  # equity 0 fallback → injected -3% <= -2% limit = breach
        max_ticks=2,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].daily_loss_breached is True
    assert reports[0].gate_decisions["000660"].allowed is True   # tick 1: kill not yet tripped
    assert reports[1].gate_decisions["000660"].allowed is False  # tick 2: auto-tripped → entry frozen
    assert "kill_switch_active" in reports[1].gate_decisions["000660"].reasons
    data = json.loads(ks.read_text(encoding="utf-8"))
    assert data["active"] is True
    assert data["reason"].startswith("auto:daily_loss_breach")


def test_run_order_loop_auto_kill_off_leaves_switch_untouched(tmp_path):
    """R2-a opt-out: with auto_kill_on_breach False the breach only blocks entries via the RiskEngine
    + alerts (prior behaviour) — the kill file is never written and entries are not frozen next tick."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    ks = tmp_path / "kill_switch.json"
    reports = run_order_loop(
        runtime, rt, boot,
        candidates=[_candidate()],
        kill_switch_path=ks,
        auto_kill_on_breach=False,
        account_equity=0.0, daily_pnl_pct=-3.0,
        max_ticks=2,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].daily_loss_breached is True
    assert reports[1].gate_decisions["000660"].allowed is True  # NOT tripped
    assert not ks.exists()  # kill file never written


def test_run_order_loop_auto_kill_idempotent(tmp_path):
    """R2-a: KillSwitch.activate is idempotent — a persisting breach across ticks does NOT re-write the
    file (a fresh reader that loads ACTIVE returns early), so the activation timestamp is stable."""
    import json
    runtime, rt = _rt(tmp_path, price=72600.0)
    ks = tmp_path / "kill_switch.json"
    boot1 = boot_rehydrate_or_halt(rt, holdings=())
    run_order_loop(
        runtime, rt, boot1, kill_switch_path=ks, auto_kill_on_breach=True,
        account_equity=0.0, daily_pnl_pct=-3.0, max_ticks=1,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    first = json.loads(ks.read_text(encoding="utf-8"))
    assert first["active"] is True
    # a second run re-breaches while the file is already ACTIVE → activate returns early, no re-write
    runtime2, rt2 = _rt(tmp_path, price=72600.0)
    boot2 = boot_rehydrate_or_halt(rt2, holdings=())
    run_order_loop(
        runtime2, rt2, boot2, kill_switch_path=ks, auto_kill_on_breach=True,
        account_equity=0.0, daily_pnl_pct=-3.0, max_ticks=1,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    second = json.loads(ks.read_text(encoding="utf-8"))
    assert second["activated_at"] == first["activated_at"]  # unchanged = not re-written


def test_run_order_loop_drawdown_breach_never_trips_kill(tmp_path):
    """STR-5(`STRATEGY.md` §8 대표님 "킬라인은 굳이?"): a cumulative-drawdown breach (peak 100M vs
    live 91M = 9% >= 8%) is a WARNING — it must NOT trip the kill switch and must NOT gate entries.
    구 계약(R2-a DD auto-trip)은 폐지됐다: 감쇠는 사이저 dd 곱수 0.5×, 기록은 회고 의제 원장."""
    runtime, rt = _rt(tmp_path, price=72600.0, live_equity=91_000_000.0)
    rt.position_store.save(
        RuntimeState(positions={}, declared_external=frozenset(), peak_equity_krw=100_000_000.0)
    )
    boot = boot_rehydrate_or_halt(rt, holdings=())
    ks = tmp_path / "kill_switch.json"
    reports = run_order_loop(
        runtime, rt, boot,
        candidates=[_candidate()],
        kill_switch_path=ks,
        auto_kill_on_breach=True,
        account_equity=91_000_000.0,
        max_ticks=2,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].dd_breached is True
    assert reports[0].daily_loss_breached is False
    assert not ks.exists()                                        # 킬스위치 무접촉
    assert reports[1].gate_decisions["000660"].allowed is True    # 진입 게이트도 열린 채


def test_run_order_loop_reloads_candidates_live(tmp_path):
    """C1a: candidate_reloader sources the candidate set LIVE each tick (always returns the current
    list), so a newly-scanned symbol becomes entry-eligible without a restart — the boot snapshot is
    not frozen for the session."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    polls = {"n": 0}

    def reloader():
        polls["n"] += 1
        return [_candidate("000660")] if polls["n"] >= 2 else []  # tick 1: empty, tick 2+: fresh

    reports = run_order_loop(
        runtime, rt, boot,
        candidate_reloader=reloader,
        max_ticks=2,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert "000660" not in reports[0].gate_decisions  # tick 1: no candidates yet
    assert "000660" in reports[1].gate_decisions      # tick 2: reloaded -> now evaluated


def test_run_order_loop_restart_recovers_latest_candidates(tmp_path):
    """C1a (Codex safety MAJOR): a supervised restart re-enters run_order_loop with the boot
    candidates, but the SHARED reloader caches the latest set — so the loop sources the latest
    candidates, never reverting to a stale boot snapshot. Modeled here by re-running run_order_loop
    (a restart) against the SAME reloader whose cache already advanced past the boot set."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    boot = boot_rehydrate_or_halt(rt, holdings=())

    from stockbot.app.runtime.observe_loop import ScenarioQueueReloader
    from stockbot.scenario.scenario_queue import Archetype, ScenarioRecord
    from stockbot.shared.utils.env_loader import Settings

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    # The reloader serves the tick the candidate_view embedded in each active scenario record (S4-6c1).
    _rec = ScenarioRecord(
        symbol="000660", playbook="SWING_BREAKOUT", archetype=Archetype.BREAKOUT,
        entry1=72000.0, stop=70000.0, candidate_view=_candidate("000660"),
    )
    reloader = ScenarioQueueReloader(settings, records_fn=lambda: [_rec])

    # first run loads + caches the latest set
    r1 = run_order_loop(
        runtime, rt, boot, candidates=[], candidate_reloader=reloader.current,
        max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert "000660" in r1[0].gate_decisions

    # a RESTART re-enters with the empty boot candidates; the cached reloader still serves the latest
    r2 = run_order_loop(
        runtime, rt, boot, candidates=[], candidate_reloader=reloader.current,
        max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert "000660" in r2[0].gate_decisions  # NOT reverted to the empty boot snapshot


def test_run_loop_manages_boot_adopted_position(tmp_path):
    """A position re-adopted at boot flows into the loop's managed set and is dry-run-managed."""
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0
    )
    rt.position_store.save(
        RuntimeState(
            positions={"005930": _position("005930", 10)},
            declared_external=frozenset(),
        )
    )
    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10),))
    reports = run_order_loop(
        runtime, rt, boot, max_ticks=1,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert "005930" in reports[0].managed_symbols
    assert reports[0].manage_evals["005930"].priced is True


def test_run_order_loop_clean_return_under_supervise(tmp_path):
    """A bounded loop returns cleanly -> supervise must NOT restart it (intentional stop)."""
    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    calls: list[int] = []

    def target() -> None:
        calls.append(1)
        run_order_loop(
            runtime, rt, boot, max_ticks=1,
            sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
        )

    rep = supervise(target, sleep_fn=lambda _: None)
    assert rep.runs == 1
    assert rep.halted is False
    assert len(calls) == 1


# --------------------------- S7: supervised entrypoint ---------------------------


def test_supervised_normal_run_clean_return(tmp_path):
    """Empty balance + cold store -> boot yields nothing to manage -> a bounded run returns
    cleanly -> supervise does NOT restart (an intentional stop, not a crash)."""
    runtime, _ = _rt(tmp_path)  # no holdings
    report = run_supervised_order_loop(
        runtime, max_ticks=2,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert report.runs == 1
    assert report.crashes == 0
    assert report.halted is False


def test_supervised_halt_is_clean_stop_not_restart_storm(tmp_path):
    """An unattributable holding makes boot raise OrderLoopHalt. That is a DELIBERATE stop, not a
    crash: run_supervised_order_loop catches it and returns cleanly (alerted), so supervise does
    NOT restart-storm into the same halt until the breaker trips."""
    runtime, _ = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)])  # held, cold store -> unattributable
    alerts: list[str] = []
    report = run_supervised_order_loop(
        runtime, max_ticks=2, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert report.runs == 1          # one boot attempt
    assert report.crashes == 0       # HALT is not a crash
    assert report.halted is False    # the crash-loop breaker never tripped
    assert any("ORDER LOOP HALT" in a for a in alerts)


def test_supervised_corrupt_store_is_clean_stop(tmp_path):
    """A corrupt durable state store will NOT self-heal on restart — like HALT it is a deliberate
    stop (operator must repair), NOT a crash to retry. run_supervised catches StateStoreError and
    returns cleanly (alerted), so supervise does not restart-storm."""
    runtime, rt = _rt(tmp_path)
    rt.position_store.path.write_text("{not valid json")  # corrupt the boot-reconcile state file
    alerts: list[str] = []
    report = run_supervised_order_loop(
        runtime, max_ticks=2, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert report.runs == 1
    assert report.crashes == 0
    assert report.halted is False
    assert any("DURABLE STATE CORRUPT" in a for a in alerts)


def test_supervised_order_gate_closed_is_clean_stop(tmp_path):
    """A non-trading env (env!=paper or ENABLE_TRADING off) makes the gated KisOrderClient raise
    OrderGateError during _build(). That is a DELIBERATE config stop, not a crash: restarting
    would re-raise the same gate error until the breaker trips. run_supervised catches it and
    returns cleanly (alerted), so supervise does NOT restart-storm. Codex MINOR (2026-06-02)."""
    runtime, _ = _rt(tmp_path)
    builds: list[int] = []

    def gated_build():
        builds.append(1)
        raise OrderGateError("env is not a trading env")

    alerts: list[str] = []
    report = run_supervised_order_loop(
        runtime, build_runtime=gated_build, max_ticks=1, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert builds == [1]              # built once, never restarted into the same gate error
    assert report.runs == 1
    assert report.crashes == 0       # gate-closed is not a crash
    assert report.halted is False    # breaker never tripped
    assert any("ORDER GATE CLOSED" in a for a in alerts)


def test_supervised_crash_restarts_and_reboots(tmp_path):
    """A genuine crash (a build/boot exception that is NOT OrderLoopHalt) is restarted by
    supervise, and each restart RE-BUILDS + RE-BOOTS (fresh OrderRuntime, durable re-sync)."""
    runtime, _ = _rt(tmp_path)
    builds: list[int] = []

    def flaky_build():
        builds.append(1)
        if len(builds) == 1:
            raise RuntimeError("transient boot failure")
        return build_order_runtime(runtime)  # second attempt succeeds

    report = run_supervised_order_loop(
        runtime, build_runtime=flaky_build, max_ticks=1,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert report.runs == 2          # crashed once, restarted, ran clean
    assert report.crashes == 1
    assert report.halted is False
    assert len(builds) == 2          # re-built (re-booted) on the restart


def test_resolve_kill_switch_path_default_and_override(tmp_path):
    """The kill switch is a GLOBAL operator control at the SHARED state root (not the mode
    partition); KILL_SWITCH_PATH overrides."""
    default = _resolve_kill_switch_path(
        Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    )
    assert default == (tmp_path / "state" / "kill_switch.json")

    override = _resolve_kill_switch_path(
        Settings({"DATA_STATE_DIR": str(tmp_path / "state"),
                  "KILL_SWITCH_PATH": str(tmp_path / "custom.json")}, "test")
    )
    assert override == (tmp_path / "custom.json")


def test_make_alert_writes_durable_log_and_degrades(tmp_path):
    """Alerts append to a durable jsonl AND log CRITICAL; a write failure (here: the path is a
    directory) degrades to a logged error, never crashing the loop."""
    from stockbot.shared.utils.log_partition import dated_log_partition_paths
    log_path = tmp_path / "alerts.jsonl"
    alert = _make_alert(log_path)
    alert("naked inventory 005930")
    # D4: 알림은 날짜파티션(alerts-<date>.jsonl)에 자기-라우팅 → span 으로 읽기.
    body = "".join(p.read_text(encoding="utf-8") for p in dated_log_partition_paths(tmp_path, "alerts"))
    assert "naked inventory 005930" in body

    # a path whose PARENT cannot be created (parent is an existing file) must NOT raise
    blocker = tmp_path / "blocker"
    blocker.write_text("x")
    _make_alert(blocker / "alerts.jsonl")("this must not crash")


def test_make_alert_fans_out_to_notify(tmp_path):
    """P1-1: _make_alert with a notify callback fans the message out (Telegram) after the durable write."""
    from stockbot.shared.utils.log_partition import dated_log_partition_paths
    sent: list[str] = []
    alert = _make_alert(tmp_path / "alerts.jsonl", notify=lambda m: sent.append(m) or True)
    alert("daily loss limit breached")
    assert sent == ["daily loss limit breached"]
    body = "".join(p.read_text(encoding="utf-8") for p in dated_log_partition_paths(tmp_path, "alerts"))
    assert "daily loss limit breached" in body


# --------------------------------------------------------------------------- #
# P1-3: _detect_transitions (pure managed-set diff → calm transition lines)
# --------------------------------------------------------------------------- #
def test_detect_transitions_build():
    managed = {"005930": _position(qty=10)}
    lines = _detect_transitions({}, managed)
    assert len(lines) == 1
    assert "진입 체결" in lines[0] and "005930" in lines[0]


def test_detect_transitions_full_exit():
    prev = {"005930": (10, _state_label(PositionState.INITIAL_RISK))}
    lines = _detect_transitions(prev, {})
    assert lines == ["🔴 청산 완료: 005930"]


def test_detect_transitions_scale_out():
    p = _position(qty=10)
    prev = {"005930": (10, _state_label(p.state))}
    managed = {"005930": _dc_replace(p, qty_open=5)}
    lines = _detect_transitions(prev, managed)
    assert len(lines) == 1
    assert "부분 청산" in lines[0] and "10→5" in lines[0]


def test_detect_transitions_state_change():
    p = _position(qty=10)
    prev = {"005930": (10, _state_label(p.state))}  # initial_risk
    managed = {"005930": _dc_replace(p, state=PositionState.TP1_LOCKED)}
    lines = _detect_transitions(prev, managed)
    assert len(lines) == 1
    assert "상태 변화" in lines[0] and "initial_risk→tp1_locked" in lines[0]


def test_detect_transitions_calm_tick_is_silent():
    # No change (a trailing micro-raise of current_stop without a state change is intentionally NOT
    # a transition — only the discrete state matters, so a rally doesn't spam).
    p = _position(qty=10)
    prev = {"005930": (10, _state_label(p.state))}
    managed = {"005930": _dc_replace(p, current_stop=p.current_stop + 500.0, high_water_price=p.entry_price + 1000)}
    assert _detect_transitions(prev, managed) == []


def test_detect_transitions_tp1_combined_emits_both():
    # A real TP1 fill: qty_open decreases AND state→TP1_LOCKED in one tick → BOTH lines (distinct facts).
    p = _position(qty=10)
    prev = {"005930": (10, _state_label(p.state))}
    managed = {"005930": _dc_replace(p, qty_open=6, state=PositionState.TP1_LOCKED)}
    lines = _detect_transitions(prev, managed)
    assert len(lines) == 2
    assert any("부분 청산" in x for x in lines)
    assert any("상태 변화" in x for x in lines)


def test_detect_transitions_grow():
    # 불타기 (qty_open increases) is surfaced as a distinct '추가 매수' line.
    p = _position(qty=10)
    prev = {"005930": (10, _state_label(p.state))}
    managed = {"005930": _dc_replace(p, qty_open=15, qty_initial=15)}
    lines = _detect_transitions(prev, managed)
    assert len(lines) == 1
    assert "추가 매수" in lines[0] and "10→15" in lines[0]


def test_run_order_loop_crash_leaves_running_not_stopped(tmp_path):
    """P1-2 invariant #4 (load-bearing): a CRASH (exception out of the loop) must NOT stamp 'stopped' —
    the last 'running' stays so the external checker detects the hang (no finally writes 'stopped')."""
    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    beats: list[tuple[int, str]] = []

    def _boom_sleep(_s):
        raise RuntimeError("simulated crash between ticks")

    with pytest.raises(RuntimeError):
        run_order_loop(
            runtime, rt, boot, max_ticks=None,  # unbounded → reaches sleep_fn after tick 1
            sleep_fn=_boom_sleep, now_fn=lambda: _FRI_MIDDAY,
            heartbeat=lambda tick, status: beats.append((tick, status)),
        )
    statuses = [s for _, s in beats]
    assert "running" in statuses
    assert "stopped" not in statuses  # the CRASH path must never stamp 'stopped'


def test_run_order_loop_raising_heartbeat_does_not_crash(tmp_path):
    """P1-2 safe_fire: a RAISING heartbeat callback must NOT crash the loop (defense-in-depth)."""
    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())

    def _boom_hb(tick, status):
        raise RuntimeError("heartbeat write exploded")

    reports = run_order_loop(
        runtime, rt, boot, max_ticks=2,
        sleep_fn=lambda _s: None, now_fn=lambda: _FRI_MIDDAY, heartbeat=_boom_hb,
    )
    assert len(reports) == 2  # loop survived the raising side-channel


def test_run_order_loop_writes_heartbeat_running_then_stopped(tmp_path):
    """P1-2: the loop stamps a 'running' heartbeat each tick and a 'stopped' on the clean max_ticks exit."""
    runtime, rt = _rt(tmp_path)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    beats: list[tuple[int, str]] = []
    run_order_loop(
        runtime, rt, boot, max_ticks=2,
        sleep_fn=lambda _s: None, now_fn=lambda: _FRI_MIDDAY,
        heartbeat=lambda tick, status: beats.append((tick, status)),
    )
    assert ("running") in [s for _, s in beats]
    assert beats[-1] == (2, "stopped")  # clean exit stamps 'stopped' last
    assert beats.count((1, "running")) == 1 and beats.count((2, "running")) == 1


def test_main_boot_guard_failure_exits_nonzero(tmp_path):
    """Boot guard runs FIRST in main(); a bad KIS_ENV must exit non-zero, never proceed to trade."""
    env_file = tmp_path / "bad.env"
    env_file.write_text("KIS_ENV=bogus\nKIS_BASE_URL=https://example.com\n")
    with pytest.raises(SystemExit) as exc:
        main(["--env-file", str(env_file)])
    assert exc.value.code == 1


# --------------------------- S7+: durable position persistence (restart re-adopt) ---------------------------


def test_unsaved_held_position_halts_at_boot(tmp_path):
    """Without persistence a held bot position is unattributable at boot -> HALT (the very gap the
    per-tick persist closes). Confirms the failure mode is real + fail-safe (HALT, not silent)."""
    _, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)])
    with pytest.raises(OrderLoopHalt):
        boot_rehydrate_or_halt(rt)  # empty store + held 005930 -> unattributable


def test_loop_persists_positions_for_restart_readopt(tmp_path):
    """The loop persists managed positions each tick, so a restart re-derives the CURRENT positions
    (re_adopt) instead of re-reading an empty store and HALTing the held inventory."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0)
    pos = _position("005930", 10)
    rt.position_store.save(RuntimeState(positions={"005930": pos}, declared_external=frozenset()))

    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10),))
    assert "005930" in boot.managed  # re_adopt, NOT halt

    run_order_loop(
        runtime, rt, boot, max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY
    )
    reloaded = rt.position_store.load()
    assert "005930" in reloaded.positions  # the run persisted the current managed set


def test_persist_preserves_declared_external(tmp_path):
    """Re-saving bot positions each tick must PRESERVE the operator's declared_external (the
    quarantine declaration is never dropped just because the loop re-wrote its own positions)."""
    runtime, rt = _rt(
        tmp_path, balance_rows=[_balance_row(BINGGRAE, 1, avg=72600.0)], price=72600.0
    )
    rt.position_store.save(
        RuntimeState(positions={}, declared_external=frozenset({BINGGRAE}))
    )
    boot = boot_rehydrate_or_halt(rt, holdings=(_h(BINGGRAE, 1, avg=72600.0),))
    assert BINGGRAE in boot.declared_external

    run_order_loop(
        runtime, rt, boot, max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY
    )
    reloaded = rt.position_store.load()
    assert BINGGRAE in reloaded.declared_external  # not dropped by the per-tick re-save


# --------------------------- Fix D: crash-window BUY-fill recovery ---------------------------


def test_boot_recovers_crash_window_fill_with_stop(tmp_path):
    """A BUY that filled but whose Position was never persisted (crash before build) is re-adopted
    at boot from its durable open-BUY intent: the Position is rebuilt at the broker's fill price
    (holding avg) with the INTENDED stop, re-arming the synthetic stop instead of HALTing."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10, avg=70200.0),))
    assert "005930" in boot.recovered
    pos = boot.managed["005930"]
    assert pos.current_stop == pytest.approx(69000.0)   # intended stop re-armed
    assert pos.entry_price == pytest.approx(70200.0)    # broker's actual fill (holding avg)
    assert pos.qty_open == 10
    assert "005930" not in boot.blocked_symbols


def test_boot_recovery_rejects_fill_at_or_below_stop_blocks_not_halt(tmp_path):
    """If the recovered fill price is at/below the intended stop (W2: an unmanageable position) the
    recovery REJECTS -> the held shares are BLOCKED (surface as naked), never HALT, never an
    invalid Position."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=68000.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no=None,
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10, avg=68500.0),))  # avg <= stop
    assert "005930" not in boot.managed       # not re-adopted (invalid)
    assert "005930" not in boot.recovered
    assert "005930" in boot.blocked_symbols   # surfaced as naked, NOT halted


def test_in_flight_intent_survives_boot_not_wiped(tmp_path):
    """An open-BUY intent whose fill has NOT yet reached the balance at boot (symbol not held) is not
    recovered yet, but must SURVIVE into the ledger and stay persisted — so once the fill appears a
    later restart recovers it instead of HALTing. Without seeding it would be wiped by the first
    per-tick save and the eventual fill would HALT as unattributable."""
    runtime, rt = _rt(tmp_path, balance_rows=[], price=70500.0)  # nothing held yet
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=())
    assert "005930" in boot.open_buys      # survives (not held -> not recovered, not halted)
    assert "005930" not in boot.managed
    run_order_loop(
        runtime, rt, boot, max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY
    )
    reloaded = rt.position_store.load()
    assert "005930" in reloaded.open_buys  # NOT wiped by the per-tick save


def test_boot_alerts_on_legacy_open_buy_without_commit_price(tmp_path):
    """ⓑ 점화 preflight(P4): commit_price 없는(pre-RG-M2) surviving open-BUY 인텐트는 RG-M2 gross 노출이
    FLOOR(stop_loss)로 UNDER-count되므로(그 종목분 cap이 헐거움) 부팅 시 1회 표면화한다(차단 아님 — 진입은
    막지 않되 침묵하지 않는다). 보유 안 된 심볼이라 surviving_open_buys로 살아남고, commit_price=None이라
    legacy alert 발화."""
    runtime, rt = _rt(tmp_path, balance_rows=[], price=70500.0)  # nothing held -> intent survives
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
            # commit_price 미지정 = None (legacy pre-RG-M2 durable state)
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=())
    assert "005930" in boot.open_buys
    alerts: list[str] = []
    run_order_loop(
        runtime, rt, boot, max_ticks=1, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert any("NO commit_price" in a for a in alerts), alerts


def test_boot_no_legacy_alert_when_open_buy_has_commit_price(tmp_path):
    """대조: commit_price를 가진 인텐트(RG-M2 이후)는 gross가 결정론적(qty*commit_price)이라 legacy alert가
    발화하지 않는다 — ⓑ 경고가 진짜 under-count 케이스에만 한정됨을 고정."""
    runtime, rt = _rt(tmp_path, balance_rows=[], price=70500.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
            commit_price=71000.0,  # RG-M2 결정론 commitment
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=())
    alerts: list[str] = []
    run_order_loop(
        runtime, rt, boot, max_ticks=1, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert not any("NO commit_price" in a for a in alerts)


# --------------------------- B-1-6① 휴장일 캘린더 session 게이트 ---------------------------


class _StubTradingCalendar:
    """is_open_day가 고정값(True/False/None)을 돌려주는 KR 거래일 캘린더 스텁."""

    def __init__(self, open_day):
        self._open = open_day
        self.queried: list[str] = []

    def is_open_day(self, yyyymmdd: str):
        self.queried.append(yyyymmdd)
        return self._open


def test_holiday_calendar_closes_session_entry_gate(tmp_path):
    """B-1-6①: 평일 장중 시각이라도 캘린더가 '휴장 확정(False)'이면 session_open=False →
    진입 게이트 닫힘(공휴일에 INTRADAY 오라벨로 닫힌 시장에 주문 시도하던 갭). 청산은 session
    무게이트라 무관(EXIT-always-allowed 기존 테스트가 고정)."""
    from dataclasses import replace as dc_replace

    runtime, rt = _rt(tmp_path)
    cal = _StubTradingCalendar(False)  # 공휴일(평일인데 휴장)
    rt2 = dc_replace(rt, trading_calendar=cal)
    report = order_tick(runtime, rt2, {}, now=_FRI_MIDDAY)
    assert report.session_open is False
    assert report.holiday_closed is True   # 시간외/주말이 아니라 캘린더-확정 휴장(관측 구분)
    assert cal.queried == ["20260529"]  # trading_date(YYYYMMDD)로 질의


def test_holiday_calendar_unknown_keeps_session_open(tmp_path):
    """캘린더 모름(None — paper 키 미지원/장애)이면 기존 요일/시각 라벨 유지(날조 금지)."""
    from dataclasses import replace as dc_replace

    runtime, rt = _rt(tmp_path)
    rt2 = dc_replace(rt, trading_calendar=_StubTradingCalendar(None))
    report = order_tick(runtime, rt2, {}, now=_FRI_MIDDAY)
    assert report.session_open is True  # 평일 장중 + 모름 → 현행 유지
    assert report.holiday_closed is False


def test_holiday_calendar_open_day_unchanged(tmp_path):
    """개장일 확정(True)은 현행과 동일(게이트 무영향)."""
    from dataclasses import replace as dc_replace

    runtime, rt = _rt(tmp_path)
    rt2 = dc_replace(rt, trading_calendar=_StubTradingCalendar(True))
    report = order_tick(runtime, rt2, {}, now=_FRI_MIDDAY)
    assert report.session_open is True


# --------------------------- B-1-4 trading arm (unattended-BUY defense) ---------------------------


def _boot(rt):
    return boot_rehydrate_or_halt(rt, holdings=())


def test_run_order_loop_disarmed_when_require_arm_and_no_arm(tmp_path):
    """REQUIRE_TRADING_ARM on + no (fresh) arm file → the tick is DISARMED: new entries paused.
    The unattended launchd case — even ENABLE_TRADING left on places no BUYs without a fresh arm."""
    runtime, rt = _rt(tmp_path)
    reports = run_order_loop(
        runtime, rt, _boot(rt), max_ticks=1,
        require_trading_arm=True, arm_path=tmp_path / "trading_arm.json",  # absent → disarmed
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].trading_disarmed is True
    assert reports[0].orders_submitted == 0


def test_run_order_loop_armed_with_fresh_arm(tmp_path):
    """REQUIRE_TRADING_ARM on + a FRESH arm (armed_until in the future) → NOT disarmed (entries
    allowed). The attended-session case: the operator armed via --arm-minutes."""
    arm_path = tmp_path / "trading_arm.json"
    arm_for_minutes(arm_path, 60.0, _FRI_MIDDAY)  # armed for 60 min from the loop's clock
    runtime, rt = _rt(tmp_path)
    reports = run_order_loop(
        runtime, rt, _boot(rt), max_ticks=1,
        require_trading_arm=True, arm_path=arm_path,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].trading_disarmed is False


def test_run_order_loop_disarmed_when_require_arm_and_arm_path_none(tmp_path):
    """Misconfig fail-CLOSED: REQUIRE_TRADING_ARM on but arm_path is None (no resolvable arm file) →
    DISARMED, never fail-open into trading. `require_arm and (arm_path is None or ...)` short-circuits."""
    runtime, rt = _rt(tmp_path)
    reports = run_order_loop(
        runtime, rt, _boot(rt), max_ticks=1,
        require_trading_arm=True, arm_path=None,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].trading_disarmed is True


def test_run_order_loop_arm_not_consulted_when_require_off(tmp_path):
    """Opt-in: REQUIRE_TRADING_ARM off (default) → the arm is never consulted; trading_disarmed is
    always False even with no arm file. Existing behaviour is unchanged."""
    runtime, rt = _rt(tmp_path)
    reports = run_order_loop(
        runtime, rt, _boot(rt), max_ticks=1,
        require_trading_arm=False, arm_path=tmp_path / "trading_arm.json",  # absent, but ignored
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert reports[0].trading_disarmed is False


def test_run_order_loop_disarms_when_arm_expires_midsession(tmp_path):
    """An arm valid 10 min disarms once the clock passes it (re-read each tick): armed at t0,
    disarmed at t0+11min. Pins the mid-session expiry path."""
    arm_path = tmp_path / "trading_arm.json"
    arm_for_minutes(arm_path, 10.0, _FRI_MIDDAY)
    runtime, rt = _rt(tmp_path)
    # tick 1 at _FRI_MIDDAY (armed), tick 2 at +11 min (expired → disarmed)
    clock = iter([_FRI_MIDDAY, _FRI_MIDDAY + timedelta(minutes=11)])
    reports = run_order_loop(
        runtime, rt, _boot(rt), max_ticks=2,
        require_trading_arm=True, arm_path=arm_path,
        sleep_fn=lambda _: None, now_fn=lambda: next(clock),
    )
    assert reports[0].trading_disarmed is False  # within the 10-min window
    assert reports[1].trading_disarmed is True   # expired → disarmed


def test_boot_recovery_alerts_operator(tmp_path):
    """A crash-window recovery must ALERT the operator (a Position was reconstructed from balance +
    intent, to be verified against the broker)."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10, avg=70200.0),))
    alerts: list[str] = []
    run_order_loop(
        runtime, rt, boot, max_ticks=1, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert any("recovered crash-window BUY fill" in a for a in alerts)


# --------------------------- S8 Risk Reviewer fixes ---------------------------


def test_clamp_survivor_surfaced_naked_not_silent_external(tmp_path):
    """MAJOR-1: a clamp/surplus boot survivor (held, blocked, NOT managed) is bot-owned — it must
    be surfaced as NAKED, never silently classified EXTERNAL (which the naked detector suppresses)
    so the unprotected bot inventory bleeds unseen."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 4)], price=68000.0)
    report = order_tick(runtime, rt, {}, boot_blocked=["005930"], now=_FRI_MIDDAY)
    assert "005930" not in report.ownership.external_symbols  # bot-owned, NOT external
    assert [r.symbol for r in report.naked_findings] == ["005930"]  # surfaced naked, not silent
    assert "005930" in report.blocked_symbols


def test_boot_alerts_on_clamp_survivor(tmp_path):
    """MAJOR-1: the boot reconcile must ALERT on clamp/surplus survivors (real held bot inventory
    with no synthetic stop) — previously only the LiveRuntime summary was logged."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 4)], price=68000.0)
    pos = _position("005930", 10)  # managed 10 vs balance 4 -> clamp survivor
    rt.position_store.save(RuntimeState(positions={"005930": pos}, declared_external=frozenset()))
    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 4),))
    assert "005930" in boot.blocked_symbols

    alerts: list[str] = []
    run_order_loop(
        runtime, rt, boot, max_ticks=1, alert=alerts.append,
        sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY,
    )
    assert any("clamp/surplus survivors" in a for a in alerts)


# --------------------------- clamp/surplus survivor re-protection (S8 MAJOR-1 follow-up) ---------------------------


def test_clamp_survivor_reprotected_managed_clamped(tmp_path):
    """A clamp survivor is RE-ADOPTED clamped to the live balance — the synthetic stop re-arms on
    the remaining shares — AND stays blocked. It is MANAGED (protected), no longer naked."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 4)], price=70500.0)
    pos = _position("005930", 10)  # managed 10 vs balance 4
    rt.position_store.save(RuntimeState(positions={"005930": pos}, declared_external=frozenset()))

    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 4),))
    assert boot.managed["005930"].qty_open == 4   # clamped to the live balance
    assert "005930" in boot.blocked_symbols        # still blocked (anomalous)

    report = order_tick(
        runtime, rt, dict(boot.managed), boot_blocked=boot.blocked_symbols, now=_FRI_MIDDAY
    )
    assert "005930" in report.managed_symbols
    assert report.naked_findings == ()             # managed -> protected, not naked


def test_surplus_survivor_not_managed_surfaced_naked(tmp_path):
    """A surplus survivor (balance > managed = unexplained extra) is NOT auto-managed (anomalous);
    it stays blocked and is surfaced as NAKED each tick for operator triage."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 15)], price=70500.0)
    pos = _position("005930", 10)  # managed 10 vs balance 15
    rt.position_store.save(RuntimeState(positions={"005930": pos}, declared_external=frozenset()))

    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 15),))
    assert "005930" not in boot.managed            # anomalous -> not re-adopted
    assert "005930" in boot.blocked_symbols

    report = order_tick(
        runtime, rt, dict(boot.managed), boot_blocked=boot.blocked_symbols, now=_FRI_MIDDAY
    )
    assert [r.symbol for r in report.naked_findings] == ["005930"]  # surfaced naked, not silent


def test_naked_summation_resolves_symbol_from_composite_managed(tmp_path):
    """공존 live 슬라이스 A: naked 검출은 managed(복합키)의 그 심볼 qty_open **합산** vs broker symbol
    잔고. managed 를 복합키로 시딩해도 심볼 축 합산이 정확(오늘 1 setup 이라 합산=단일 = byte-identical).
    합산 == 잔고 → naked 0(관리분 보호)."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0)
    pos = _dc_replace(_position("005930", 10), strategy_id="S04_swing_breakout")
    managed = {make_position_key("005930", "S04_swing_breakout"): pos}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    assert report.naked_findings == ()             # 합산 10 == 잔고 10 → 보호(naked 아님)
    assert "005930" in report.managed_symbols       # 리포트는 bare symbol


def test_naked_surplus_detected_with_composite_managed(tmp_path):
    """복합키 managed(qty 10) vs 잔고 15 → 초과 5주는 합성스톱 없음 = naked surface(심볼 축 초과)."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 15)], price=70500.0)
    pos = _dc_replace(_position("005930", 10), strategy_id="S04_swing_breakout")
    managed = {make_position_key("005930", "S04_swing_breakout"): pos}
    report = order_tick(runtime, rt, managed, now=_FRI_MIDDAY)
    assert [r.symbol for r in report.naked_findings] == ["005930"]
    assert [r.qty for r in report.naked_findings] == [5]  # 초과 15-10


def test_clamp_survivor_synthetic_stop_fires(tmp_path):
    """End to end: the re-protected clamp survivor's synthetic stop fires (price <= stop ->
    FULL_EXIT) on the CLAMPED qty — the re-armed protection actually protects."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 4)], price=68000.0)  # <= stop 69000
    pos = _position("005930", 10)
    rt.position_store.save(RuntimeState(positions={"005930": pos}, declared_external=frozenset()))

    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 4),))
    report = order_tick(
        runtime, rt, dict(boot.managed), boot_blocked=boot.blocked_symbols, now=_FRI_MIDDAY
    )
    assert report.exits_submitted == 1                       # the clamped survivor's stop fired
    assert report.exit_submissions["005930"].qty == 4        # on the clamped qty


# --------------------------- durable date-keyed daily P&L (S8 MAJOR-2 full fix) ---------------------------


def test_daily_pnl_survives_same_day_restart(tmp_path):
    """The durable daily-loss gate (Risk Reviewer MAJOR-2): a SAME-day restart RESTORES the day's
    realized P&L from the store instead of zeroing it (a restart no longer forgets the day's loss)."""
    runtime, rt = _rt(tmp_path, price=70500.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        daily_realized_pnl_krw=5000.0, realized_pnl_date="2026-05-29",  # _FRI_MIDDAY trading date
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=())
    assert boot.daily_realized_pnl_krw == 5000.0

    reports = run_order_loop(
        runtime, rt, boot, max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY
    )
    assert reports[0].mtm_realized_krw == 5000.0  # same day -> restored, not zeroed
    assert rt.position_store.load().daily_realized_pnl_krw == 5000.0  # re-persisted


def test_daily_pnl_resets_on_new_trading_day(tmp_path):
    """A boot on a NEW trading day resets the daily realized P&L to 0 — the daily-loss limit is
    genuinely DAILY, never cumulative-since-an-old-boot."""
    runtime, rt = _rt(tmp_path, price=70500.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        daily_realized_pnl_krw=5000.0, realized_pnl_date="2026-05-28",  # yesterday
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=())

    reports = run_order_loop(
        runtime, rt, boot, max_ticks=1, sleep_fn=lambda _: None, now_fn=lambda: _FRI_MIDDAY
    )
    assert reports[0].mtm_realized_krw == 0.0                          # new day -> reset
    assert rt.position_store.load().realized_pnl_date == "2026-05-29"  # advanced to today


def test_open_buy_intent_holding_is_bot_owned_not_external(tmp_path):
    """Codex CRITICAL-1: crash-window — a HELD symbol that is a durable open-BUY intent (fill landed
    mid-run after a restart; not yet managed, no fresh OSM order) must classify BOT-OWNED via
    ledger.open_buys so _detect_naked surfaces it LOUDLY — not EXTERNAL (silently suppressed with
    no synthetic stop). Mirrors the boot_blocked surfacing contract."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=70500.0)
    ledger = LoopLedger(open_buys={"005930": OpenBuyIntent(
        order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
        run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
    )})
    report = order_tick(runtime, rt, {}, ledger=ledger, now=_FRI_MIDDAY)
    assert "005930" not in report.ownership.external_symbols  # bot-owned via open_buys
    assert [r.symbol for r in report.naked_findings] == ["005930"]  # surfaced, not suppressed


def test_boot_recovery_caps_qty_at_intent(tmp_path):
    """Codex shakeout #3: the broker holds MORE than the bot ever ordered (a manual buy mixed into
    the crash window). The recovered Position is capped at intent.qty — the excess must NOT sit
    under the bot's stop (a stop-fire would SELL shares the bot never sized); it stays un-managed
    and surfaces in-run as a managed-surplus naked finding."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 25)], price=70500.0)
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"005930": OpenBuyIntent(
            order_id="paper-x:005930:1", symbol="005930", qty=10, stop_loss=69000.0,
            run_id=runtime.run_id, created_at_utc=NOW, broker_order_no="0000117057",
        )},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 25, avg=70200.0),))
    assert "005930" in boot.recovered
    pos = boot.managed["005930"]
    assert pos.qty_open == 10 and pos.qty_initial == 10   # capped at the intent, NOT the held 25
    assert pos.current_stop == pytest.approx(69000.0)


# --------------------------- P2-2: adaptive candidate poll budget ---------------------------


def _many_candidates(n: int):
    """n distinct 돌파 candidates (6-digit symbols). 트리거 72000 < the test price 72600 so the
    watcher fires IMMEDIATE → poll-tier HOT; activation never fires (no rvol producer) so no order."""
    return [_candidate(f"00{i:04d}") for i in range(n)]


def test_order_tick_uniform_polls_all_candidates_without_scheduler(tmp_path):
    """Back-compat: with NO scheduler, every candidate is polled (order_tick's pre-P2-2 contract)."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    cands = _many_candidates(6)
    report = order_tick(runtime, rt, {}, candidates=cands, now=_FRI_MIDDAY)
    polled = set(report.snapshots) & {c.symbol for c in cands}
    assert len(polled) == 6  # all candidates polled (uniform)


def test_order_tick_scheduler_limits_candidate_polls_to_budget(tmp_path):
    """With a scheduler, only a budget-bounded subset of candidates is polled this tick (the other
    candidates get NO snapshot and are skipped by the entry loop — re-polled later per cadence)."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=3))
    cands = _many_candidates(10)
    report = order_tick(
        runtime, rt, {}, candidates=cands, now=_FRI_MIDDAY, scheduler=sched, now_mono=100.0,
    )
    polled = set(report.snapshots) & {c.symbol for c in cands}
    assert len(polled) == 3  # exactly the budget — NOT all 10
    # The entry GATE is still evaluated for ALL candidates (cheap, no fetch) so a block surfaces even
    # for an UNPOLLED candidate — the budget only limits the price snapshot, not the gate.
    assert {c.symbol for c in cands} <= set(report.gate_decisions)


def test_order_tick_managed_always_polled_outside_budget(tmp_path):
    """Invariant #1: a managed position is force-polled (synthetic-stop price) EVERY tick and never
    consumes the candidate budget — the budget still buys the full N candidate snapshots on top."""
    runtime, rt = _rt(tmp_path, balance_rows=[_balance_row("005930", 10)], price=72600.0)
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=2))
    managed = {"005930": _position("005930", 10)}
    cands = _many_candidates(8)
    report = order_tick(
        runtime, rt, managed, candidates=cands, now=_FRI_MIDDAY, scheduler=sched, now_mono=100.0,
    )
    assert "005930" in report.snapshots  # managed force-polled (mandatory), regardless of budget
    polled_cands = set(report.snapshots) & {c.symbol for c in cands}
    assert len(polled_cands) == 2  # full candidate budget preserved (managed did NOT steal a slot)
    # the managed symbol is NOT a scheduler entry (force-polled, never budgeted)
    assert sched.entry("005930") is None


def test_order_tick_expired_candidate_not_polled_or_scheduled(tmp_path):
    """Invariant #3: an expired candidate consumes NO poll budget (it cannot enter) and is not even
    scheduled — even when the budget had room for it."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8))  # budget > #candidates (room to spare)
    fresh = _candidate("000660")
    expired = _dc_replace(_candidate("000111"), expires_at="2026-05-29T04:00:00+00:00")  # 1h before now
    report = order_tick(
        runtime, rt, {}, candidates=[fresh, expired], now=_FRI_MIDDAY,
        scheduler=sched, now_mono=100.0,
    )
    assert "000660" in report.snapshots      # fresh polled
    assert "000111" not in report.snapshots  # expired NOT polled despite spare budget
    assert sched.entry("000111") is None     # and never scheduled


def test_order_tick_records_polled_candidate_tier(tmp_path):
    """A polled candidate's poll-tier is recorded so the scheduler re-prioritises its next poll. price
    72600 > 트리거 72000 → watcher IMMEDIATE → actionable intent → HOT, scheduled forward."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=4))
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate("000660", trigger_level=72000.0)],
        now=_FRI_MIDDAY, scheduler=sched, now_mono=100.0,
    )
    assert "000660" in report.snapshots
    e = sched.entry("000660")
    assert e is not None
    assert e.tier is Tier.HOT          # IMMEDIATE trigger → HOT cadence
    assert e.next_check_at > 100.0     # scheduled forward (cadence applied)


def test_order_tick_fetch_failure_backs_off_only_polled(tmp_path):
    """Invariant #5: a POLLED candidate with no usable price is recorded as a fetch failure (cadence
    backs off); an UNPOLLED candidate (not selected this tick) keeps a clean schedule — never recorded
    as a failure it didn't have. price=None → every snapshot is a None (no-price) gap."""
    runtime, rt = _rt(tmp_path, price=None)  # inquire-price returns empty → snapshot None
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=2))
    cands = [
        _dc_replace(c, candidate_types=("EVENT_DRIVEN",)) for c in _many_candidates(6)
    ]
    report = order_tick(
        runtime, rt, {}, candidates=cands, now=_FRI_MIDDAY, scheduler=sched, now_mono=100.0,
    )
    polled = set(report.snapshots) & {c.symbol for c in cands}
    assert len(polled) == 2  # budget
    for sym in polled:  # polled-but-priceless → recorded fetch_ok=False → backed off
        e = sched.entry(sym)
        # backoff 배수 상한 = stale_cap(60s)/cadence. 빠른 폴 family(EVENT_DRIVEN·COLD 30s)라야
        # 배수가 1.0 을 넘는다 — 스윙 family(COLD 90s)는 이미 상한보다 길어 1.0 고정이다.
        assert e is not None and e.stale_mult > 1.0
    for sym in {c.symbol for c in cands} - polled:  # unpolled → schedule untouched (no entry created)
        assert sched.entry(sym) is None


def test_order_tick_fresh_first_row_survives_duplicate_expired_row(tmp_path):
    """Codex MINOR fix: expiry is keyed on the FIRST row per symbol (the dedup winner the entry loop
    evaluates), so a FRESH first row is NOT blocked by a later duplicate row that happens to be
    expired — exactly the pre-P2-2 per-candidate behaviour, restored after the symbol-level refactor."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8))
    fresh = _candidate("000660")  # no expires_at → fresh
    dup_expired = _dc_replace(_candidate("000660"), expires_at="2026-05-29T04:00:00+00:00")  # 1h ago
    report = order_tick(
        runtime, rt, {}, candidates=[fresh, dup_expired], now=_FRI_MIDDAY,
        scheduler=sched, now_mono=100.0,
    )
    assert "000660" in report.snapshots        # fresh first row keeps the symbol polled/tradeable
    assert sched.entry("000660") is not None   # and scheduled (recorded)


def test_order_tick_expired_first_row_blocks_symbol(tmp_path):
    """The inverse: when the dedup-winning FIRST row is expired, the symbol is blocked (not polled,
    not scheduled) even if a later duplicate row is fresh — matching the old first-row-wins skip."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8))
    expired_first = _dc_replace(_candidate("000660"), expires_at="2026-05-29T04:00:00+00:00")
    fresh_later = _candidate("000660")
    report = order_tick(
        runtime, rt, {}, candidates=[expired_first, fresh_later], now=_FRI_MIDDAY,
        scheduler=sched, now_mono=100.0,
    )
    assert "000660" not in report.snapshots    # expired first row (dedup winner) blocks the symbol
    assert sched.entry("000660") is None


def test_run_order_loop_threads_scheduler_across_ticks(tmp_path):
    """Integration (deep-review coverage gap): run_order_loop threads the scheduler + per-tick tick_mono
    into order_tick, so the budget applies and tiers are RECORDED across ticks via the PRODUCTION path
    (not a hand-injected now_mono). 5 candidates, budget 2, 2 ticks → each tick polls exactly 2, and the
    scheduler accrues entries for the polled symbols across ticks (cross-tick cadence is real)."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    boot = boot_rehydrate_or_halt(rt, holdings=())
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=2))
    cands = _many_candidates(5)
    mono = iter([10.0, 11.0, 12.0, 13.0])  # start anchor + one tick_mono per tick (no max_runtime read)
    reports = run_order_loop(
        runtime, rt, boot,
        candidates=cands,
        max_ticks=2,
        sleep_fn=lambda _: None,
        now_fn=lambda: _FRI_MIDDAY,
        mono_fn=lambda: next(mono),
        scheduler=sched,
    )
    assert len(reports) == 2
    for rep in reports:  # the budget applied EACH tick through the production threading
        polled = set(rep.snapshots) & {c.symbol for c in cands}
        assert len(polled) == 2
    # tick 1's polled symbols are not due again at tick 2 (cadence 2s > the 1s mono step), so tick 2
    # polls DIFFERENT candidates → the scheduler accrued >= 3 distinct entries across the two ticks.
    assert len({c.symbol for c in cands if sched.entry(c.symbol) is not None}) >= 3


def test_order_tick_reports_kis_call_count(tmp_path):
    """P2-7: OrderTickReport carries THIS process's rolling KIS call count (last 60s), sourced from the
    per-process limiter on the LiveRuntime, surfaced in redacted(). A tick makes >=1 data call
    (balance + snapshots) counted by the transport's limiter.acquire()."""
    runtime, rt = _rt(tmp_path, price=72600.0)
    report = order_tick(runtime, rt, {}, candidates=[_candidate()], now=_FRI_MIDDAY)
    assert report.kis_calls_in_window > 0
    assert "kis_calls_in_window" in report.redacted()


def test_a_feed_that_never_priced_is_unknown_age_not_fresh(tmp_path):
    """safety-audit S3-5: 부팅 후 **시세를 한 번도 못 받은** 상태는 "신선"이 아니라 **미상**이다.

    구 코드는 첫 폴링 틱에 ``feed_fresh_at = now`` 로 anchor 해, 40 분째 죽은 피드로 재기동하면
    15 분 동안 FRESH 를 보고했다(fail-OPEN 창). 이제 실가격을 받은 틱에만 anchor 가 전진하고,
    나이 미상은 ``stale_stage(None)`` 이 ENTRY_FROZEN 으로 받는다(청산 무접촉)."""
    from stockbot.risk.stale_guard import StaleStage

    runtime, rt = _rt(tmp_path, price=None)   # 피드가 가격을 한 번도 주지 않는다
    boot_rehydrate_or_halt(rt, holdings=())
    ledger = LoopLedger()

    first = order_tick(
        runtime, rt, {}, candidates=[_candidate()], ledger=ledger, now=_FRI_MIDDAY,
    )
    assert first.stale_stage is StaleStage.ENTRY_FROZEN
    assert ledger.feed_fresh_at is None                   # anchor 는 여전히 비어 있다
    assert not any(row.submitted for row in first.submissions.values())


def test_stale_quote_feed_freezes_entries_after_15_minutes(tmp_path):
    """STR-15 §8 시세 stale 단계: 피드가 15분 넘게 아무 가격도 못 주면 **신규 진입만** 얼린다.

    **실가격 1건**을 받은 틱이 anchor 를 놓고(FRESH), 그 뒤 피드가 죽은 채 20 분이 지나면
    ENTRY_FROZEN → data_quality 가 STALE 로 승격돼 RiskEngine 이 진입을 hard-block 한다.
    보호 청산 경로는 이 게이트를 지나지 않는다(EXIT-always-allowed).
    """
    from datetime import timedelta

    from stockbot.risk.stale_guard import StaleStage

    runtime, rt = _rt(tmp_path, price=72600.0)   # 살아있는 피드로 anchor 를 놓는다
    boot_rehydrate_or_halt(rt, holdings=())
    ledger = LoopLedger()

    first = order_tick(
        runtime, rt, {}, candidates=[_candidate()], ledger=ledger, now=_FRI_MIDDAY,
    )
    assert first.stale_stage is StaleStage.FRESH          # 실가격 수신 = anchor 전진
    assert ledger.feed_fresh_at == _FRI_MIDDAY

    dead_runtime, dead_rt = _rt(tmp_path / "dead", price=None)   # 같은 원장, 죽은 피드
    later = order_tick(
        dead_runtime, dead_rt, {}, candidates=[_candidate()], ledger=ledger,
        now=_FRI_MIDDAY + timedelta(minutes=20),
    )
    assert later.stale_stage is StaleStage.ENTRY_FROZEN
    assert not any(row.submitted for row in later.submissions.values())
