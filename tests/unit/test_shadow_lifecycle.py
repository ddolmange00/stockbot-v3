"""flow/10 D0-S1 — faithful-shadow 반사실 진입 (ShadowBook.consider_entry).

observe_loop(주문 0)가 would_trigger 한 후보를 실관측가로 반사실 진입하고 ENTRY_SNAPSHOT/FILL 을
counterfactual 파티션 trade_events.jsonl 로 흘리는지 검증. 관리·청산(S2)·observe 배선(S3)은 별 슬라이스.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

import pytest

from engine.exit_attribution import trade_event_partition_paths
from engine.orchestration.runtime.shadow_lifecycle import (
    DEFAULT_SHADOW_RISK_BUDGET_KRW,
    ShadowBook,
)
from engine.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from engine.shared.contracts.feed_models import PriceSnapshot

_TS = "2026-06-27T01:00:00+00:00"
_NOW = datetime(2026, 6, 27, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260627010000-ab12"


def _cand(
    symbol: str = "005930",
    *,
    allowed_playbooks: tuple[str, ...] = ("INTRADAY_ORB",),
    scenario_stop: float | None = 70000.0,
    scenario_entry: float | None = 72000.0,
    scenario_target: float | None = 80000.0,
    market_cap_krw: float | None = 5.0e11,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=allowed_playbooks,
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=market_cap_krw,
        scenario_entry=scenario_entry, scenario_stop=scenario_stop, scenario_target=scenario_target,
    )


def _snap(symbol: str = "005930", *, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path, *, risk_budget_krw: float = DEFAULT_SHADOW_RISK_BUDGET_KRW) -> ShadowBook:
    return ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=risk_budget_krw)


def _events(tmp_path) -> list[dict]:
    # D4: ShadowBook 가 now(KST)로 날짜파티션 회전하므로 span-glob 으로 전 파티션 읽기.
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    return out


# ----------------------------------------------------------------- 진입 양성
def test_would_trigger_opens_counterfactual_position(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert opened is True
    assert "005930" in book.positions
    pos = book.positions["005930"].position
    # 진입가 = 관측가, stop = scenario_stop, per_share_risk = 2000, 1R = entry-stop
    assert pos.entry_price == 72000.0
    assert pos.initial_stop == 70000.0
    assert pos.per_share_risk == 2000.0
    # nominal fixed-R: floor(100_000 / 2000) = 50
    assert pos.qty_initial == 50 and pos.qty_open == 50
    assert pos.current_stop == 70000.0 and pos.high_water_price == 72000.0


def test_entry_emits_entry_snapshot_and_fill(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    evs = _events(tmp_path)
    types = sorted(e["event_type"] for e in evs)
    assert types == ["ENTRY_SNAPSHOT", "FILL"]
    snap_ev = next(e for e in evs if e["event_type"] == "ENTRY_SNAPSHOT")
    p = snap_ev["payload"]
    # D1 native stamp: setup_archetype = allowed_playbooks[0]
    assert p["setup_archetype"] == "INTRADAY_ORB"
    assert p["entry_avg_fill_price_krw"] == 72000.0
    assert p["initial_stop_price_krw"] == 70000.0
    assert p["initial_risk_per_share_krw"] == 2000.0
    assert p["target_qty"] == 50
    fill_ev = next(e for e in evs if e["event_type"] == "FILL")
    assert fill_ev["payload"]["qty"] == 50
    assert fill_ev["payload"]["price_krw"] == 72000.0
    assert fill_ev["payload"]["side"] == "LONG"
    # 같은 trade_id 로 페어링
    assert snap_ev["trade_id"] == fill_ev["trade_id"] == "counterfactual-20260627010000-ab12:005930:1"


# ----------------------------------------------------------------- 진입 음성
def test_no_entry_when_not_would_trigger(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(_cand(), _snap(), would_trigger=False, now=_NOW)
    assert opened is False
    assert book.positions == {}
    assert _events(tmp_path) == []


def test_no_reentry_when_already_held(tmp_path):
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is True
    # 같은 종목 재시도 → 거부(종목당 1·order_loop already-managed 게이트 거울)
    assert book.consider_entry(_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW) is False
    assert len(book.positions) == 1
    assert sum(1 for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT") == 1


def test_no_entry_when_scenario_stop_missing(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(scenario_stop=None), _snap(), would_trigger=True, now=_NOW
    )
    assert opened is False
    assert book.positions == {}


def test_no_entry_when_stop_at_or_above_price(tmp_path):
    """stop >= price → long per_share_risk <= 0 → 진입 불가(Position 계약·날조 금지)."""
    book = _book(tmp_path)
    # stop 72000 == price 72000
    assert book.consider_entry(
        _cand(scenario_stop=72000.0), _snap(price=72000.0), would_trigger=True, now=_NOW
    ) is False
    # stop 73000 > price 72000
    assert book.consider_entry(
        _cand(scenario_stop=73000.0), _snap(price=72000.0), would_trigger=True, now=_NOW
    ) is False
    assert book.positions == {}


def test_no_entry_when_qty_below_one(tmp_path):
    """budget 이 per_share_risk 보다 작아 floor → 0 주 → 진입 거부."""
    book = _book(tmp_path, risk_budget_krw=1000.0)  # per_share_risk 2000 > budget → qty 0
    opened = book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert opened is False
    assert book.positions == {}


def test_no_entry_when_price_non_finite(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(), PriceSnapshot(symbol="005930", ts_iso=_TS, price=float("nan")),
        would_trigger=True, now=_NOW,
    )
    assert opened is False


# ----------------------------------------------------------------- 사이징·결정론
@pytest.mark.parametrize(
    "budget,stop,price,expected_qty",
    [
        (100_000.0, 70000.0, 72000.0, 50),   # 100000 / 2000
        (100_000.0, 71500.0, 72000.0, 200),  # 100000 / 500
        (50_000.0, 70000.0, 72000.0, 25),    # 50000 / 2000
    ],
)
def test_sizing_floor_budget_over_risk(tmp_path, budget, stop, price, expected_qty):
    book = _book(tmp_path, risk_budget_krw=budget)
    book.consider_entry(_cand(scenario_stop=stop), _snap(price=price), would_trigger=True, now=_NOW)
    assert book.positions["005930"].position.qty_initial == expected_qty


def test_event_id_deterministic_and_idempotent(tmp_path):
    """event_id = (source, trade_id, qty, price) stable(ts 제외) → writer 세션 멱등 dedup."""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    evs = _events(tmp_path)
    ids = [e["event_id"] for e in evs]
    assert len(ids) == len(set(ids)) == 2  # 2 distinct stable ids


def test_no_lookahead_keys_in_feature_snapshot(tmp_path):
    """feature_snapshot 은 scan-time provenance 만 — look-ahead(exit_/realized_/mfe...) 키 0
    (EntrySnapshot.__post_init__ 가드를 통과해 진입 성공하면 증명)."""
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is True
    snap_ev = next(e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT")
    fs = snap_ev["payload"]["feature_snapshot"]
    assert fs["run_id"] == _RUN_ID
    assert fs["scenario_stop"] == 70000.0
    assert not any(
        str(k).startswith(("exit_", "realized_", "mfe", "mae", "giveback", "pnl")) for k in fs
    )


# ----------------------------------------------------------------- fail-soft
def test_emit_failure_does_not_kill_entry(tmp_path):
    """writer.emit 예외 → 관찰 보호(consider_entry 생존·포지션은 생성). per-event try 격리."""
    book = _book(tmp_path)

    def _boom(event):
        raise OSError("disk full")

    book._writer.emit = _boom  # type: ignore[method-assign]
    # 예외 전파 없이 진입 처리(포지션 등록은 emit 성공과 무관·관찰 보호 우선)
    opened = book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW)
    assert opened is True
    assert "005930" in book.positions


# ----------------------------------------------------------------- 생성자 가드
def test_invalid_risk_budget_rejected(tmp_path):
    with pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=0.0)
    with pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=float("nan"))


# ----------------------------------------------------- MAX_POSITIONS parity (order_loop 미러)
def test_max_positions_caps_new_symbol_entries(tmp_path):
    # order_loop RiskEngine._chk_max_positions parity: a full book hard-blocks a NEW symbol so the
    # counterfactual cohort never records more concurrent positions than the real account would
    # (deep-review MAJOR: with would_trigger now live, an uncapped book over-enters in trending regimes).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, max_positions=2)
    assert book.consider_entry(_cand("000001"), _snap("000001"), would_trigger=True, now=_NOW) is True
    assert book.consider_entry(_cand("000002"), _snap("000002"), would_trigger=True, now=_NOW) is True
    # third DISTINCT symbol → book full → blocked (not an order; honest no-entry)
    assert book.consider_entry(_cand("000003"), _snap("000003"), would_trigger=True, now=_NOW) is False
    assert set(book.positions) == {"000001", "000002"}


def test_max_positions_default_mirrors_riskparams(tmp_path):
    from engine.risk.risk_engine import RiskParams
    book = ShadowBook(tmp_path, run_id=_RUN_ID)  # no override
    assert book._max_positions == RiskParams().max_positions


def test_invalid_max_positions_rejected(tmp_path):
    with pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id=_RUN_ID, max_positions=0)


# ================================================================= D0-S2 관리·청산
# entry=72000 stop=70000 R=2000 qty=50 (budget 100k). tp1=74000 tp2=76000 breakeven=72000.
def _entered(tmp_path) -> ShadowBook:
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is True
    return book


def test_manage_noop_when_symbol_not_held(tmp_path):
    book = _book(tmp_path)
    book.consider_manage("999999", _snap(price=72000.0), now=_NOW)  # 보유 0 → no-op
    assert _events(tmp_path) == []


def test_hold_updates_high_water_no_emit(tmp_path):
    book = _entered(tmp_path)
    before = len(_events(tmp_path))
    book.consider_manage("005930", _snap(price=73000.0), now=_NOW)  # stop<price<tp1 → HOLD
    assert len(_events(tmp_path)) == before  # 신규 emit 0
    pos = book.positions["005930"].position
    assert pos.high_water_price == 73000.0  # high_water 만 상향
    assert pos.current_stop == 70000.0 and pos.qty_open == 50


def test_stop_hit_full_exit_closes_trade(tmp_path):
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # price<=stop → FULL_EXIT
    assert "005930" not in book.positions  # book 에서 제거
    evs = _events(tmp_path)
    closed = next(e for e in evs if e["event_type"] == "TRADE_CLOSED")
    p = closed["payload"]
    assert p["exit_reason"] == "PROTECTIVE_STOP_HIT"
    assert p["exit_tier"] == "FINAL"
    assert p["closed_qty"] == 50
    assert p["exit_avg_fill_price_krw"] == 69000.0  # 반사실 체결가 = 관측가(DD-3, stop 아님)
    # realized_gross = (69000-72000)*50 = -150000
    assert p["pnl"]["realized_gross_pnl_krw"] == pytest.approx(-150000.0)
    # net/R = D2 비용(commission+증권거래세) 차감 후 산출(상세 검증 = test_d2_*)
    assert p["pnl"]["realized_net_pnl_krw"] == pytest.approx(-157957.5)
    assert p["pnl"]["realized_r_multiple"] == pytest.approx(-1.579575)


def test_exit_fill_price_is_observed_not_target(tmp_path):
    """DD-3: TP 체결가 = 관측가(74500), tp_target(74000) 아님 — 시뮬 broker 없음."""
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # price>=tp1 → PARTIAL
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    exit_fill = fills[-1]  # 진입 FILL 후 청산 FILL
    assert exit_fill["payload"]["price_krw"] == 74500.0  # 관측가(74000 tp_target 아님)


def test_tp1_partial_raises_stop_and_keeps_managing(tmp_path):
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1
    sp = book.positions["005930"]  # 아직 보유(부분청산)
    pos = sp.position
    assert pos.qty_open == 30  # 50 - floor(50*0.4)=20
    assert pos.current_stop == 72000.0  # breakeven raise
    assert pos.state.value == "tp1_locked"
    evs = _events(tmp_path)
    assert any(e["event_type"] == "STOP_MOVED" for e in evs)  # breakeven 상향
    sig = next(e for e in evs if e["event_type"] == "EXIT_SIGNAL")
    assert sig["payload"]["exit_reason"] == "TAKE_PROFIT"
    assert sig["payload"]["exit_tier"] == "TP1"
    assert sig["payload"]["exit_qty"] == 20


def test_trail_raise_emits_stop_moved_only(tmp_path):
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1 → TP1_LOCKED
    book.consider_manage("005930", _snap(price=76500.0), now=_NOW)  # tp2 → RUNNER, stop trail
    assert "005930" in book.positions
    n_before = len(_events(tmp_path))
    book.consider_manage("005930", _snap(price=78000.0), now=_NOW)  # RUNNER trail raise
    new_evs = _events(tmp_path)[n_before:]
    assert [e["event_type"] for e in new_evs] == ["STOP_MOVED"]  # 청산 아님·stop 상향만
    assert book.positions["005930"].position.state.value == "runner"


def test_multi_leg_full_close_accumulates_all_legs(tmp_path):
    """TP1(20)→TP2(15)→trailing stop(15) = closed_qty 50·exit VWAP 전 leg 누적(winner ~0R 왜곡 차단)."""
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1: 20 @ 74500
    book.consider_manage("005930", _snap(price=76500.0), now=_NOW)  # tp2: 15 @ 76500, RUNNER, stop→74500
    book.consider_manage("005930", _snap(price=74000.0), now=_NOW)  # 74000<74500 trailing stop → FULL_EXIT 15 @ 74000
    assert "005930" not in book.positions
    closed = next(e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED")
    p = closed["payload"]
    assert p["closed_qty"] == 50  # 20+15+15
    # exit VWAP = (20*74500 + 15*76500 + 15*74000)/50
    expected_vwap = (20 * 74500 + 15 * 76500 + 15 * 74000) / 50
    assert p["exit_avg_fill_price_krw"] == pytest.approx(expected_vwap)
    assert p["exit_reason"] == "TRAILING_STOP_HIT"  # current_stop(74500) > initial(70000)
    # realized_gross = (vwap - 72000)*50
    assert p["pnl"]["realized_gross_pnl_krw"] == pytest.approx((expected_vwap - 72000.0) * 50)


def test_non_finite_price_holds_no_emit_no_change(tmp_path):
    book = _entered(tmp_path)
    before = len(_events(tmp_path))
    nan_snap = PriceSnapshot(symbol="005930", ts_iso=_TS, price=float("nan"))
    book.consider_manage("005930", nan_snap, now=_NOW)  # data_ok False → HOLD
    assert len(_events(tmp_path)) == before
    pos = book.positions["005930"].position
    assert pos.qty_open == 50 and pos.current_stop == 70000.0  # 불변


def test_round_trip_events_to_closed_trade(tmp_path):
    """학습루프 물리 경로: shadow emit → trade_events.jsonl → build_closed_trades → ClosedTrade."""
    from engine.exit_attribution import build_closed_trades
    from engine.shared.contracts.trade_journal import TradeEvent

    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit full exit
    raw = [TradeEvent.from_dict(e) for e in _events(tmp_path)]
    trades = build_closed_trades(raw)
    assert len(trades) == 1
    ct = trades[0]
    assert ct.entry.symbol == "005930"
    assert ct.entry.setup_archetype == "INTRADAY_ORB"  # D1 native stamp 보존
    assert ct.outcome is not None
    assert ct.outcome.exit_reason.value == "PROTECTIVE_STOP_HIT"
    assert ct.outcome.closed_qty == 50


def test_manage_emit_fail_soft(tmp_path):
    book = _entered(tmp_path)

    def _boom(event):
        raise OSError("disk full")

    book._writer.emit = _boom  # type: ignore[method-assign]
    # 청산 처리 중 emit 예외 → 관찰 보호(crash 없음·포지션은 book 에서 제거됨)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    assert "005930" not in book.positions


# ============================ D2 KR 비용모델 — realized_net/R 배선 ============================
def test_d2_realized_net_and_r_on_full_exit(tmp_path):
    """KR 비용(commission 양측+증권거래세 매도) 차감 → realized_net/R 산출. slippage 미차감(관측가 체결)."""
    from engine.exit_attribution import build_closed_trades
    from engine.shared.contracts.trade_journal import TradeEvent

    book = _entered(tmp_path)  # 진입 72000·stop 70000·qty=floor(100000/2000)=50
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit full exit @69000(관측가)
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])
    assert len(trades) == 1
    pnl = trades[0].outcome.pnl
    assert pnl is not None
    # gross = (69000-72000)*50 = -150000
    assert pnl.realized_gross_pnl_krw == pytest.approx(-150000.0)
    # commission = 0.015% * (72000*50 + 69000*50) = 0.00015 * 7_050_000 = 1057.5
    assert pnl.commission_krw == pytest.approx(1057.5)
    # 증권거래세 = 0.20% * (69000*50) = 0.002 * 3_450_000 = 6900
    assert pnl.securities_transaction_tax_krw == pytest.approx(6900.0)
    assert pnl.agriculture_surtax_krw == pytest.approx(0.0)  # 농특세 번들(이중계상 금지)
    # net = -150000 - 1057.5 - 6900 = -157957.5 · R = net/(2000*50)
    assert pnl.realized_net_pnl_krw == pytest.approx(-157957.5)
    assert pnl.realized_r_multiple == pytest.approx(-1.579575)
    # 비용 차감 → net < gross(부호 무관 비용은 항상 손익 악화)
    assert pnl.realized_net_pnl_krw < pnl.realized_gross_pnl_krw


def test_d2_costs_reduce_net_on_winning_trade(tmp_path):
    """승리 trade도 비용만큼 net < gross(비용 항상 차감·realized_r net 기반)."""
    from engine.exit_attribution import build_closed_trades
    from engine.shared.contracts.trade_journal import TradeEvent

    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1 partial(stop→breakeven)
    book.consider_manage("005930", _snap(price=71900.0), now=_NOW)  # breakeven stop → 잔량 청산(전체 win)
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])
    pnl = trades[0].outcome.pnl
    assert pnl is not None and pnl.realized_gross_pnl_krw > 0  # 전체 gross 양(+)
    assert pnl.commission_krw > 0 and pnl.securities_transaction_tax_krw > 0
    assert pnl.realized_net_pnl_krw < pnl.realized_gross_pnl_krw  # 비용만큼 감소
    assert pnl.realized_r_multiple is not None


def test_d2_custom_cost_model_injected(tmp_path):
    """cost_model 주입 가능(0 요율 → net == gross·비용 0)."""
    from engine.exit_attribution import build_closed_trades
    from engine.shared.contracts.trade_journal import TradeEvent
    from engine.shared.quant.cost_model import KrCostModel

    book = ShadowBook(tmp_path, run_id=_RUN_ID,
                      cost_model=KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0))
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    pnl = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])[0].outcome.pnl
    assert pnl.commission_krw == pytest.approx(0.0) and pnl.securities_transaction_tax_krw == pytest.approx(0.0)
    assert pnl.realized_net_pnl_krw == pytest.approx(pnl.realized_gross_pnl_krw)  # 비용 0 → net == gross


# ============================ D7 durable 페어링 (재시작/overnight·swing cohort 선결) ============================
_BOOK_FILE = "shadow_book.json"
_RUN_ID_2 = "counterfactual-20260628010000-cd34"  # 재시작 = 새 run_id namespace


def test_d7_persist_after_entry(tmp_path):
    book = _entered(tmp_path)
    path = tmp_path / _BOOK_FILE
    assert path.exists()
    data = json.loads(path.read_text())
    rec = data["positions"]["005930"]
    assert rec["trade_id"] == book.positions["005930"].trade_id
    assert rec["position"]["entry_price"] == 72000.0
    assert rec["position"]["qty_open"] == 50


def test_d7_restore_open_position_across_restart(tmp_path):
    book1 = _entered(tmp_path)
    tid = book1.positions["005930"].trade_id
    # 새 프로세스 시뮬: 다른 run_id 로 같은 파티션에서 부팅 → 복원
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert "005930" in book2.positions
    sp = book2.positions["005930"]
    assert sp.trade_id == tid  # 이전 run 의 trade_id 보존(새 run_id 아님)
    assert sp.position.entry_price == 72000.0 and sp.position.qty_open == 50


def test_d7_restored_position_closes_with_original_trade_id(tmp_path):
    """핵심 swing cross-restart 증명: run A 진입 → run B 재시작 복원 → run B 청산 → CLOSED 페어링(orphan 차단)."""
    from engine.exit_attribution import build_closed_trades
    from engine.shared.contracts.trade_journal import TradeEvent, TradeStatus

    book1 = _entered(tmp_path)  # run A 진입(ENTRY_SNAPSHOT/FILL durable)
    entry_tid = book1.positions["005930"].trade_id
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # run B 재시작 복원
    book2.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # run B 청산(stop_hit)
    raw = [TradeEvent.from_dict(e) for e in _events(tmp_path)]
    trades = build_closed_trades(raw)
    assert len(trades) == 1
    ct = trades[0]
    assert ct.status == TradeStatus.CLOSED            # orphan 아님 = 페어링 성공
    assert ct.entry.trade_id == entry_tid             # ENTRY(run A) ↔ CLOSE(run B) 동일 trade_id
    assert ct.outcome is not None and ct.outcome.closed_qty == 50
    # 청산 후 book 비고, 영속 파일도 비어야(재시작 시 좀비 재생성 금지)
    assert "005930" not in book2.positions
    assert json.loads((tmp_path / _BOOK_FILE).read_text())["positions"] == {}


def test_d7_restore_preserves_high_water(tmp_path):
    """복원이 trade_id 뿐 아니라 full Position(high_water 등)을 보존 — trail/breakeven 충실도."""
    book1 = _entered(tmp_path)
    book1.consider_manage("005930", _snap(price=78000.0), now=_NOW)  # HOLD·high_water 상승
    hw = book1.positions["005930"].position.high_water_price
    assert hw > 72000.0  # 상승 확인
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert book2.positions["005930"].position.high_water_price == hw  # entry 로 리셋 아님


def test_d7_no_reentry_for_restored_symbol(tmp_path):
    _entered(tmp_path)  # run A 진입(영속)
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # 복원
    # 같은 종목 would_trigger 후보 재등장 → 종목당 1 거울(복원된 포지션과 중복 진입 금지)
    assert book2.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is False


def test_d7_corrupt_book_is_fail_soft(tmp_path):
    (tmp_path / _BOOK_FILE).write_text("{ not valid json", encoding="utf-8")
    book = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # crash 금지
    assert book.positions == {}  # 손상 → 빈 book(honest·fail-soft)


def test_d7_persist_failure_does_not_kill_entry(tmp_path, monkeypatch):
    book = _book(tmp_path)
    import engine.orchestration.runtime.shadow_lifecycle as mod

    def _boom(*a, **k):
        raise OSError("disk full")

    monkeypatch.setattr(mod, "write_json", _boom)
    # 영속 실패해도 진입 자체는 성공(반사실 흐름 보호·fail-soft)
    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is True
    assert "005930" in book.positions
