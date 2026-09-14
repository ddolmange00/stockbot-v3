"""flow/10 ⑥ TradeJournalSink — order_loop fill/manage/exit → TradeEvent 가산 sink 단위테스트.

물리 학습루프(진입→FILL→ENTRY_SNAPSHOT→stop raise→STOP_MOVED→청산→TRADE_CLOSED → trade_events.jsonl
→ build_closed_trades → ClosedTrade)를 sink 레벨에서 검증한다. 실 order_loop helper(_build_position_on_fill·
_manage_position·_apply_exit_fills)는 무접촉(byte-identity)이므로 그 산출 행(FillBuildRow/ManageEvalRow/
ExitSubmissionRow/ExitFillRow) + OSM/sidecar/managed 스냅샷을 sink 메서드에 직접 주입해 emit 을 검증한다.
"""
from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, datetime
from types import SimpleNamespace

from stockbot.app.runtime.order_loop import (
    ExitFillRow,
    ExitSubmissionRow,
    FillBuildRow,
    ManageEvalRow,
)
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.execution.order_state_machine import OrderRecord, OrderState
from stockbot.learning.exit_attribution import build_closed_trades
from stockbot.learning.trade_journal_sink import TradeJournalSink
from stockbot.position.models import Position, PositionState
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from stockbot.shared.contracts.trade_journal import (
    ExitReason,
    ExitTier,
    TradeEvent,
    TradeEventType,
    TradeStatus,
)
from stockbot.shared.utils.policy_lineage import PolicyLineage

SYM = "005930"
ENTRY_OID = "run1:005930:2026-05-29T05:00:00+00:00:ab12"
EXIT_OID = "run1:005930:exit:2026-05-29T06:00:00+00:00:cd34"
T_ENTRY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
T_RAISE = datetime(2026, 5, 29, 5, 30, tzinfo=UTC)
T_EXIT = datetime(2026, 5, 29, 6, 0, tzinfo=UTC)  # 1h after entry → holding_seconds 3600


def _decision(
    *, qty: int = 10, entry: float = 70000.0, stop: float = 69000.0,
    strategy_id: str | None = None, regime_state: str | None = None,
) -> EntryDecision:
    return EntryDecision(
        schema_version=SCHEMA_VERSION, run_id="run1",
        decided_at_utc=T_ENTRY.isoformat(), trading_date="2026-05-29",
        symbol=SYM, action=EntryAction.ENTER_NOW, reason="full_size",
        qty=qty, entry_price=entry, stop_loss=stop, limit_price=None,
        per_share_risk=entry - stop, risk_amount_krw=(entry - stop) * qty,
        risk_score=12.0, rr_checked=False, hard_block=None, rvol_band="HIGH",
        strategy_id=strategy_id, regime_state=regime_state,
    )


def _position(*, entry: float = 70000.0, stop: float = 69000.0, current_stop: float | None = None,
              qty: int = 10, high: float | None = None,
              state: PositionState = PositionState.INITIAL_RISK) -> Position:
    return Position(
        run_id="run1", symbol=SYM, entry_price=entry, initial_stop=stop,
        per_share_risk=entry - stop, qty_initial=qty, qty_open=qty,
        current_stop=current_stop if current_stop is not None else stop,
        high_water_price=high if high is not None else entry,
        state=state,
    )


def _order(order_id: str, side: Side, state: OrderState, *, cum: int, avg: float | None) -> OrderRecord:
    return OrderRecord(
        order_id=order_id, run_id="run1", symbol=SYM, side=side, order_type=OrderType.MARKET,
        order_qty=10, limit_price=None, state=state, cum_filled_qty=cum, avg_fill_price=avg,
        created_at_utc=T_ENTRY.isoformat(), updated_at_utc=T_ENTRY.isoformat(),
    )


def _fake_rt(records: list[OrderRecord], sidecars: dict[str, object]) -> SimpleNamespace:
    """sink 가 READ 하는 두 표면만 제공: rt.observe.osm.all_orders() · rt.sidecar.get(order_id)."""
    osm = SimpleNamespace(all_orders=lambda: tuple(records))
    sidecar = SimpleNamespace(get=lambda oid: sidecars.get(oid))
    return SimpleNamespace(observe=SimpleNamespace(osm=osm), sidecar=sidecar)


def _read_events(log_dir) -> list[TradeEvent]:
    path = log_dir / "trade_events.jsonl"
    if not path.exists():
        return []
    return [TradeEvent.from_dict(json.loads(line)) for line in path.read_text(encoding="utf-8").splitlines() if line]


def test_live_entry_builder_stamps_policy_lineage(tmp_path) -> None:
    lineage = PolicyLineage(
        version="policy-v1-0123456789abcdef",
        config_hash="b" * 64,
        code_fingerprint="code-b",
        trial_id="trial-b",
        effective_at="2026-07-21T10:00:00+00:00",
    )
    sink = TradeJournalSink(tmp_path, policy_lineage=lineage)

    entry = sink._build_entry_snapshot(ENTRY_OID, _position(), _decision(strategy_id="S01_orb"))

    assert entry is not None
    assert entry.policy_version == lineage.version
    assert entry.policy_config_hash == lineage.config_hash
    assert entry.policy_trial_id == lineage.trial_id


# --------------------------------------------------------------------- E2E 물리 학습루프


def test_full_lifecycle_round_trip(tmp_path):
    """진입→FILL→ENTRY_SNAPSHOT→stop raise→STOP_MOVED→trailing 청산→TRADE_CLOSED 가 trade_events.jsonl
    로 흐르고 build_closed_trades 가 1 CLOSED ClosedTrade(trailing·realized gross)로 재구성한다."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()

    # 틱1: 진입 BUY terminal(최종 VWAP) — D' build 후 sink.observe_sync.
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    managed = {SYM: _position()}
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    sink.observe_sync(rt, managed, fill_rows, (), {}, T_ENTRY)

    # 틱2: trail stop raise 69000→69500 — sink.observe_protect. RUNNER 상태(trail_raise 는 RUNNER 에서만
    # 발생) → stop provenance = 트레일(F8: state 로 breakeven-arm 과 구분).
    managed = {SYM: _position(current_stop=69500.0, high=71000.0, state=PositionState.RUNNER)}
    raise_eval = {SYM: ManageEvalRow(symbol=SYM, action="trail", reason="trail_raise",
                                     would_exit=False, exit_qty=0, new_stop_loss=69500.0, priced=True)}
    sink.observe_protect(rt, managed, raise_eval, {}, {SYM: 69000.0}, T_RAISE)

    # 틱3: stop hit → FULL_EXIT SELL 제출(아직 보유) — EXIT_SIGNAL + 사유 스탬프.
    exit_eval = {SYM: ManageEvalRow(symbol=SYM, action="full_exit", reason="stop_hit",
                                    would_exit=True, exit_qty=10, new_stop_loss=69500.0, priced=True)}
    exit_sub = {SYM: ExitSubmissionRow(symbol=SYM, submitted=True, action="full_exit",
                                       reason="stop_hit", qty=10, osm_order_id=EXIT_OID,
                                       broker_order_no="0000117057")}
    sink.observe_protect(rt, managed, exit_eval, exit_sub, {SYM: 69500.0}, T_EXIT)

    # 틱4: SELL fill 완전청산 → pop. pre_exit 스냅샷에 청산 직전 포지션(RUNNER·트레일 스톱). TRADE_CLOSED.
    pre_exit = {SYM: _position(current_stop=69500.0, high=71000.0, state=PositionState.RUNNER)}
    exit_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=68500.0)
    rt2 = _fake_rt([entry_rec, exit_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    sink.observe_sync(rt2, {}, (), (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True,
                                                filled_qty=10, fill_price=68500.0,
                                                realized_krw=-15000.0, new_qty_open=0),),
                      pre_exit, T_EXIT)

    # 물리 경로 검증: 원장 → builder → ClosedTrade.
    events = _read_events(tmp_path)
    types = [e.event_type for e in events]
    assert TradeEventType.FILL in types          # 진입 fill (terminal)
    assert TradeEventType.ENTRY_SNAPSHOT in types
    assert TradeEventType.STOP_MOVED in types
    assert TradeEventType.EXIT_SIGNAL in types
    assert TradeEventType.TRADE_CLOSED in types

    trades = build_closed_trades(events)
    assert len(trades) == 1
    t = trades[0]
    assert t.status is TradeStatus.CLOSED
    assert t.entry.trade_id == ENTRY_OID
    assert t.entry.symbol == SYM
    assert t.entry.target_qty == 10
    assert t.entry.entry_avg_fill_price_krw == 70000.0
    assert t.entry.initial_risk_per_share_krw == 1000.0
    assert t.outcome is not None
    # current_stop(69500) > initial_stop(69000) → trailing 분류.
    assert t.outcome.exit_reason is ExitReason.TRAILING_STOP_HIT
    assert t.outcome.exit_tier is ExitTier.FINAL
    assert t.outcome.closed_qty == 10
    assert t.outcome.exit_decision_ts == T_EXIT.isoformat()
    assert t.outcome.holding_seconds == 3600
    assert t.outcome.pnl is not None
    assert t.outcome.pnl.realized_gross_pnl_krw == (68500.0 - 70000.0) * 10
    # honest-None: 비용 미보유 → net/R None, 경로 미보존 → excursions None.
    assert t.outcome.pnl.realized_net_pnl_krw is None
    assert t.outcome.excursions is None
    assert t.alpha_eligible is True  # trailing stop = setup edge 대상


def test_manage_decision_event_preserves_selected_and_rejected_options(tmp_path):
    sink = TradeJournalSink(tmp_path)
    sink.trade_id_by_symbol[SYM] = ENTRY_OID
    decision = {
        "selected_action": "hold",
        "selected_reason": "hold",
        "reviewed_alternatives": [{
            "decision_key": "protective_stop",
            "proposed_action": "full_exit",
            "rejection_reason": "price_above_stop",
            "facts": {"last_price": 70050.0, "current_stop": 69000.0},
        }],
    }
    row = ManageEvalRow(
        symbol=SYM, action="hold", reason="hold", would_exit=False, exit_qty=0,
        new_stop_loss=69000.0, priced=True, evaluated_at_utc=T_RAISE.isoformat(),
        decision=decision,
    )

    sink.observe_protect(
        _fake_rt([], {}), {SYM: _position()}, {SYM: row}, {}, {SYM: 69000.0}, T_RAISE,
    )

    event = next(e for e in _read_events(tmp_path)
                 if e.event_type is TradeEventType.MANAGE_DECISION)
    assert event.trade_id == ENTRY_OID
    assert event.payload["decision"] == decision
    assert event.payload["evaluated_at_utc"] == T_RAISE.isoformat()

def test_protective_stop_classified_when_never_raised(tmp_path):
    """stop 한 번도 raise 안 됨(current==initial) → PROTECTIVE_STOP_HIT(trailing 아님)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    sink.observe_sync(rt, {SYM: _position()},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10,
                                    fill_price=70000.0),), (), {}, T_ENTRY)
    exit_sub = {SYM: ExitSubmissionRow(symbol=SYM, submitted=True, action="full_exit",
                                       reason="stop_hit", qty=10, osm_order_id=EXIT_OID)}
    sink.observe_protect(rt, {SYM: _position()},
                         {SYM: ManageEvalRow(symbol=SYM, action="full_exit", reason="stop_hit",
                                             would_exit=True, exit_qty=10, new_stop_loss=69000.0,
                                             priced=True)},
                         exit_sub, {SYM: 69000.0}, T_EXIT)
    exit_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=68900.0)
    sink.observe_sync(_fake_rt([entry_rec, exit_rec], {ENTRY_OID: SimpleNamespace(decision=dec)}),
                      {}, (), (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True,
                                           filled_qty=10, fill_price=68900.0, realized_krw=-11000.0,
                                           new_qty_open=0),),
                      {SYM: _position()}, T_EXIT)
    trades = build_closed_trades(_read_events(tmp_path))
    assert len(trades) == 1
    assert trades[0].outcome.exit_reason is ExitReason.PROTECTIVE_STOP_HIT


def test_entry_snapshot_idempotent(tmp_path):
    """동일 진입을 재관측해도 ENTRY_SNAPSHOT/FILL event_id 동일(stable identity) → builder 1 trade."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    sink.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)
    # 재관측(재시작/재틱) — 동일 데이터 → 동일 event_id → dedup.
    sink2 = TradeJournalSink(tmp_path)  # fresh seen-set (재시작 모사)
    sink2.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)
    events = _read_events(tmp_path)
    snaps = [e for e in events if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    ids = {e.event_id for e in snaps}
    assert len(ids) == 1  # 두 번 기록돼도 같은 event_id
    # builder dedup → OPEN trade 1개(청산 없음).
    trades = build_closed_trades(events)
    assert len(trades) == 1
    assert trades[0].status is TradeStatus.OPEN


def test_entry_snapshot_feature_no_lookahead(tmp_path):
    """feature_snapshot 은 결정-시점 provenance 만(look-ahead 키 0) → EntrySnapshot 생성 성공·payload 확인."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    sink.observe_sync(rt, {SYM: _position()},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10,
                                    fill_price=70000.0),), (), {}, T_ENTRY)
    snap = next(e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT)
    feat = snap.payload["feature_snapshot"]
    assert feat["rvol_band"] == "HIGH"
    assert feat["run_id"] == "run1"
    assert not any(str(k).startswith(("exit_", "realized_", "mfe", "mae", "pnl")) for k in feat)


def test_open_trade_excluded_from_alpha(tmp_path):
    """미청산(TRADE_CLOSED 없음) → status OPEN → alpha_eligible False(round-trip 오염 차단)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    sink.observe_sync(rt, {SYM: _position()},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10,
                                    fill_price=70000.0),), (), {}, T_ENTRY)
    trades = build_closed_trades(_read_events(tmp_path))
    assert len(trades) == 1
    assert trades[0].status is TradeStatus.OPEN
    assert trades[0].alpha_eligible is False


def test_non_terminal_entry_emits_nothing(tmp_path):
    """부분 진입(working·non-terminal)은 FILL/ENTRY_SNAPSHOT 둘 다 미emit(최종 VWAP 미확정·중간 cum 누적 회피)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    part_rec = _order(ENTRY_OID, Side.BUY, OrderState.PARTIALLY_FILLED, cum=4, avg=70000.0)
    rt = _fake_rt([part_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    sink.observe_sync(rt, {SYM: _position(qty=4)},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=4,
                                    fill_price=70000.0),), (), {}, T_ENTRY)
    events = _read_events(tmp_path)
    assert not any(e.event_type is TradeEventType.FILL for e in events)
    assert not any(e.event_type is TradeEventType.ENTRY_SNAPSHOT for e in events)
    # trade_id 는 첫 build 에서 배정됨(이후 terminal 틱에서 FILL/snapshot emit).
    assert sink.trade_id_by_symbol[SYM] == ENTRY_OID


def test_grow_then_terminal_emits_single_entry_fill_sum_correct(tmp_path):
    """double-count 회귀핀: 같은 진입 order 가 부분(cum=4)→완전(cum=10) grow 해도 진입 FILL 은 terminal 1회
    (qty=10), 합산 = 실제 보유량과 일치(중간 cum 누적 금지)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    # 틱A: 부분(non-terminal) — 미emit, trade_id 만 배정.
    part_rec = _order(ENTRY_OID, Side.BUY, OrderState.PARTIALLY_FILLED, cum=4, avg=70000.0)
    sink.observe_sync(_fake_rt([part_rec], {ENTRY_OID: SimpleNamespace(decision=dec)}),
                      {SYM: _position(qty=4)},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=4,
                                    fill_price=70000.0),), (), {}, T_ENTRY)
    # 틱B: 완전(terminal·cum=10) — grow row.
    full_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    sink.observe_sync(_fake_rt([full_rec], {ENTRY_OID: SimpleNamespace(decision=dec)}),
                      {SYM: _position(qty=10)},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, grown=True,
                                    qty=10, fill_price=70000.0),), (), {}, T_ENTRY)
    fills = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.FILL]
    assert len(fills) == 1
    assert fills[0].payload["qty"] == 10  # 4+10 누적이 아니라 최종 cum 1회


def test_scale_out_records_all_legs_in_closed_outcome(tmp_path):
    """deep-review MAJOR 회귀핀: TP1 부분익절(50@1100)+최종청산(50@1050)이 ClosedOutcome 에 trade 전체
    (closed_qty=100·realized_gross=전 leg 합·exit VWAP)로 기록(최종 leg만 기록하던 왜곡 차단)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision(qty=100, entry=1000.0, stop=900.0)
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=100, avg=1000.0)
    # qty=100 포지션은 OrderRecord order_qty 기본 10과 무관(_apply_exit_fills 미사용·sink 직접 주입).
    pos100 = Position(run_id="run1", symbol=SYM, entry_price=1000.0, initial_stop=900.0,
                      per_share_risk=100.0, qty_initial=100, qty_open=100,
                      current_stop=900.0, high_water_price=1100.0, state=PositionState.INITIAL_RISK)
    sink.observe_sync(_fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)}),
                      {SYM: pos100},
                      (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=100,
                                    fill_price=1000.0),), (), {}, T_ENTRY)
    # TP1 부분익절 leg: SELL order FILLED(terminal), 포지션 잔존(closed=False) → 누적만, TRADE_CLOSED 아님.
    tp1_oid = "run1:005930:exit:tp1:cd34"
    tp1_rec = _order(tp1_oid, Side.SELL, OrderState.FILLED, cum=50, avg=1100.0)
    sink.observe_sync(_fake_rt([entry_rec, tp1_rec], {ENTRY_OID: SimpleNamespace(decision=dec)}),
                      {SYM: pos100}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=tp1_oid, closed=False, filled_qty=50,
                                   fill_price=1100.0, realized_krw=5000.0, new_qty_open=50),),
                      {}, T_RAISE)
    # 최종청산 leg: 나머지 50 @1050, closed=True → TRADE_CLOSED(전 leg 합산).
    fin_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=50, avg=1050.0)
    sink.observe_sync(_fake_rt([entry_rec, fin_rec], {ENTRY_OID: SimpleNamespace(decision=dec)}),
                      {}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True, filled_qty=50,
                                   fill_price=1050.0, realized_krw=2500.0, new_qty_open=0),),
                      {SYM: pos100}, T_EXIT)
    trades = build_closed_trades(_read_events(tmp_path))
    assert len(trades) == 1
    out = trades[0].outcome
    assert out.closed_qty == 100  # 50(TP1) + 50(최종), 최종 leg만(50) 아님
    # realized_gross = 50*(1100-1000) + 50*(1050-1000) = 5000 + 2500 = 7500 (최종 leg만이면 2500)
    assert out.pnl.realized_gross_pnl_krw == 7500.0
    assert out.exit_avg_fill_price_krw == (1100.0 * 50 + 1050.0 * 50) / 100  # notional VWAP


def test_closed_outcome_honest_none_when_position_missing(tmp_path):
    """honest-None: pre_exit 스냅샷에 포지션 없음(pos=None) → exit_reason UNKNOWN·pnl None(날조 금지)."""
    sink = TradeJournalSink(tmp_path)
    sink.trade_id_by_symbol[SYM] = ENTRY_OID  # in-session 추적 모사
    fin_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=68000.0)
    sink.observe_sync(_fake_rt([fin_rec], {}), {}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True, filled_qty=10,
                                   fill_price=68000.0, realized_krw=-20000.0, new_qty_open=0),),
                      {}, T_EXIT)  # pre_exit 비어있음 → pos None
    closed = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.TRADE_CLOSED]
    assert len(closed) == 1
    from stockbot.shared.contracts.trade_journal import ClosedOutcome
    out = ClosedOutcome.from_dict(closed[0].payload)
    assert out.exit_reason is ExitReason.UNKNOWN_RECONCILED_EXIT
    assert out.pnl is None
    assert out.final_stop_price_krw is None


def test_stale_protective_exit_maps_to_data_stale(tmp_path):
    """governor override: stale_protective_exit 제출 → exit_reason_by_order 가 DATA_STALE_FORCED_EXIT 운반
    → ClosedOutcome.exit_reason = DATA_STALE_FORCED_EXIT(typed governor 채널·string 미발명)."""
    sink = TradeJournalSink(tmp_path)
    sink.trade_id_by_symbol[SYM] = ENTRY_OID
    # stale protective SELL 제출(observe_protect 사유 스탬프).
    exit_sub = {SYM: ExitSubmissionRow(symbol=SYM, submitted=True, action="stale_protective_exit",
                                       reason="blind too long near stop", qty=10, osm_order_id=EXIT_OID)}
    sink.observe_protect(_fake_rt([], {}), {SYM: _position()}, {}, exit_sub, {SYM: 69000.0}, T_RAISE)
    assert sink.exit_reason_by_order[EXIT_OID]["governor"] is ExitReason.DATA_STALE_FORCED_EXIT
    # 청산 fill → ClosedOutcome 이 governor 사유 채택.
    fin_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=68000.0)
    sink.observe_sync(_fake_rt([fin_rec], {}), {}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True, filled_qty=10,
                                   fill_price=68000.0, realized_krw=-20000.0, new_qty_open=0),),
                      {SYM: _position()}, T_EXIT)
    from stockbot.shared.contracts.trade_journal import ClosedOutcome
    closed = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.TRADE_CLOSED]
    out = ClosedOutcome.from_dict(closed[0].payload)
    assert out.exit_reason is ExitReason.DATA_STALE_FORCED_EXIT


def test_in_session_entry_snapshot_not_re_emitted_per_tick(tmp_path):
    """in-session 멱등 가드: terminal BUY 가 OSM 에 남아 매 틱 재스캔돼도 ENTRY_SNAPSHOT 은 정확히 1줄
    (finalized_entry_orders 가드 — make_event_id stable 과 별개로 동일 sink 내 재emit 차단)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    # 같은 sink 으로 2 틱(terminal BUY 가 OSM 에 잔존) → 재스캔.
    sink.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)
    sink.observe_sync(rt, {SYM: _position()}, (), (), {}, T_RAISE)  # 2번째 틱: build row 없이 재스캔
    snaps = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    assert len(snaps) == 1  # 매 틱 재emit 아님


def test_partial_exit_breakeven_raise_emits_stop_moved(tmp_path):
    """deep-review MINOR 회귀핀: TP1 PARTIAL_EXIT 에 동반된 breakeven stop 상향도 STOP_MOVED 로 포착
    (action 무관·new_stop>prev 면 emit). 이전엔 TRAIL/TIGHTEN_SL 만 잡아 누락됐음."""
    sink = TradeJournalSink(tmp_path)
    sink.trade_id_by_symbol[SYM] = ENTRY_OID
    # TP1: PARTIAL_EXIT 이면서 stop 을 69000→70000(breakeven) 으로 올림.
    ev = {SYM: ManageEvalRow(symbol=SYM, action="partial_exit", reason="tp1_partial_breakeven_stop",
                             would_exit=True, exit_qty=5, new_stop_loss=70000.0, priced=True)}
    sink.observe_protect(_fake_rt([], {}), {SYM: _position(current_stop=70000.0)}, ev, {},
                         {SYM: 69000.0}, T_RAISE)
    moved = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.STOP_MOVED]
    assert len(moved) == 1
    assert moved[0].payload["new_stop"] == 70000.0
    assert moved[0].payload["prev_stop"] == 69000.0


def test_rehydrated_position_exit_not_journaled(tmp_path):
    """경계(정직): in-session 진입 추적이 없는 rehydrated/overnight 포지션의 청산은 페어링 불가 →
    orphan 이벤트를 만들지 않고 skip(cross-session journaling 은 별 슬라이스)."""
    sink = TradeJournalSink(tmp_path)  # trade_id_by_symbol 비어있음(boot rehydrate)
    fin_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=68000.0)
    sink.observe_sync(_fake_rt([fin_rec], {}), {}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True, filled_qty=10,
                                   fill_price=68000.0, realized_krw=-20000.0, new_qty_open=0),),
                      {SYM: _position()}, T_EXIT)
    # orphan(미페어링) TRADE_CLOSED/FILL 미생성.
    assert _read_events(tmp_path) == []


def test_anticipatory_stop_maps_to_typed_reason(tmp_path):
    """S0D-D1 FINDING-1 회귀핀: 라이브 선제 청산(reason='anticipatory_stop', action='full_exit')이
    UNKNOWN_RECONCILED_EXIT 로 새지 않고 typed ANTICIPATORY_STOP(alpha_eligible)로 분류·shadow parity."""
    sink = TradeJournalSink(tmp_path)
    sink.trade_id_by_symbol[SYM] = ENTRY_OID
    exit_sub = {SYM: ExitSubmissionRow(symbol=SYM, submitted=True, action="full_exit",
                                       reason="anticipatory_stop", qty=10, osm_order_id=EXIT_OID)}
    sink.observe_protect(_fake_rt([], {}), {SYM: _position()}, {}, exit_sub, {SYM: 69000.0}, T_RAISE)
    assert sink.exit_reason_by_order[EXIT_OID]["governor"] is ExitReason.ANTICIPATORY_STOP
    fin_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=69500.0)
    sink.observe_sync(_fake_rt([fin_rec], {}), {}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True, filled_qty=10,
                                   fill_price=69500.0, realized_krw=-5000.0, new_qty_open=0),),
                      {SYM: _position()}, T_EXIT)
    from stockbot.shared.contracts.trade_journal import ALPHA_EXCLUDED_EXIT_REASONS, ClosedOutcome
    closed = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.TRADE_CLOSED]
    out = ClosedOutcome.from_dict(closed[0].payload)
    assert out.exit_reason is ExitReason.ANTICIPATORY_STOP
    assert ExitReason.ANTICIPATORY_STOP not in ALPHA_EXCLUDED_EXIT_REASONS  # cohort 집계됨


def test_session_forced_flat_maps_to_typed_reason(tmp_path):
    """S01-Q2 회귀핀: 라이브 EOD 청산(reason='session_forced_flat', action='full_exit')도 UNKNOWN 아닌
    typed SESSION_FORCED_FLAT(alpha_eligible)로 분류(anticipatory 와 동일 governor 매핑 결함이었음)."""
    sink = TradeJournalSink(tmp_path)
    sink.trade_id_by_symbol[SYM] = ENTRY_OID
    exit_sub = {SYM: ExitSubmissionRow(symbol=SYM, submitted=True, action="full_exit",
                                       reason="session_forced_flat", qty=10, osm_order_id=EXIT_OID)}
    sink.observe_protect(_fake_rt([], {}), {SYM: _position()}, {}, exit_sub, {SYM: 69000.0}, T_RAISE)
    assert sink.exit_reason_by_order[EXIT_OID]["governor"] is ExitReason.SESSION_FORCED_FLAT
    fin_rec = _order(EXIT_OID, Side.SELL, OrderState.FILLED, cum=10, avg=69500.0)
    sink.observe_sync(_fake_rt([fin_rec], {}), {}, (),
                      (ExitFillRow(symbol=SYM, osm_order_id=EXIT_OID, closed=True, filled_qty=10,
                                   fill_price=69500.0, realized_krw=-5000.0, new_qty_open=0),),
                      {SYM: _position()}, T_EXIT)
    from stockbot.shared.contracts.trade_journal import ALPHA_EXCLUDED_EXIT_REASONS, ClosedOutcome
    closed = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.TRADE_CLOSED]
    out = ClosedOutcome.from_dict(closed[0].payload)
    assert out.exit_reason is ExitReason.SESSION_FORCED_FLAT
    assert ExitReason.SESSION_FORCED_FLAT not in ALPHA_EXCLUDED_EXIT_REASONS


def test_entry_snapshot_stamps_strategy_id_first_class_and_feature_snapshot(tmp_path):
    """R1: live sink ENTRY_SNAPSHOT 에 strategy_id 가 1급 필드로 스탬프되고, 기존
    feature_snapshot["strategy_id"] 기입도 병존한다(무파괴 하위호환)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision(strategy_id="S01_orb")
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    sink.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)

    snaps = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    assert len(snaps) == 1
    payload = snaps[0].payload
    assert payload["strategy_id"] == "S01_orb"  # 1급 필드
    assert payload["feature_snapshot"]["strategy_id"] == "S01_orb"  # 기존 병존


def test_entry_snapshot_strategy_id_none_when_decision_lacks_it(tmp_path):
    """R1 하위호환: decision.strategy_id 부재 → 1급 필드 None, feature_snapshot 키도 미기입(기존 동작)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()  # strategy_id=None
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    sink.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)

    snaps = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    payload = snaps[0].payload
    assert payload["strategy_id"] is None
    assert "strategy_id" not in payload["feature_snapshot"]  # 기존: None 이면 미기입


def test_entry_snapshot_stamps_market_regime_from_decision(tmp_path):
    """W5-L1b: EntryDecision.regime_state carrier → live ENTRY_SNAPSHOT
    feature_snapshot["market_regime"](cohort regime 축 — shadow prov 스탬프와 동형 키)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision(regime_state="bull")
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    sink.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)

    snaps = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    assert snaps[0].payload["feature_snapshot"]["market_regime"] == "bull"


def test_loose_entry_meta_and_full_plan_target_are_durable_in_existing_snapshot(tmp_path):
    sink = TradeJournalSink(tmp_path)
    meta = {
        "loose_entry": {
            "loose": True,
            "tranche_fraction": 1.0 / 3.0,
            "reason": "loose_immediate",
        }
    }
    dec = replace(_decision(qty=9), entry_meta=meta, plan_target_qty=27)
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=9, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (
        FillBuildRow(
            symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=9, fill_price=70000.0,
        ),
    )
    sink.observe_sync(rt, {SYM: _position(qty=9)}, fill_rows, (), {}, T_ENTRY)

    snaps = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    assert snaps[0].payload["target_qty"] == 27
    assert snaps[0].payload["feature_snapshot"]["entry_meta"] == meta


def test_entry_snapshot_market_regime_omitted_when_decision_lacks_it(tmp_path):
    """W5-L1b honest 하위호환: regime_state 부재(None·레짐 피드 없음) → 키 미기입(구 레코드 동형 —
    cohort _regime_of 는 honest-skip)."""
    sink = TradeJournalSink(tmp_path)
    dec = _decision()  # regime_state=None
    entry_rec = _order(ENTRY_OID, Side.BUY, OrderState.FILLED, cum=10, avg=70000.0)
    rt = _fake_rt([entry_rec], {ENTRY_OID: SimpleNamespace(decision=dec)})
    fill_rows = (FillBuildRow(symbol=SYM, osm_order_id=ENTRY_OID, built=True, qty=10, fill_price=70000.0),)
    sink.observe_sync(rt, {SYM: _position()}, fill_rows, (), {}, T_ENTRY)

    snaps = [e for e in _read_events(tmp_path) if e.event_type is TradeEventType.ENTRY_SNAPSHOT]
    assert "market_regime" not in snaps[0].payload["feature_snapshot"]
