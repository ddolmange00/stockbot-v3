"""flow/10 D0-S1 — faithful-shadow 반사실 진입 (ShadowBook.consider_entry).

observe_loop(주문 0)가 would_trigger 한 후보를 실관측가로 반사실 진입하고 ENTRY_SNAPSHOT/FILL 을
counterfactual 파티션 trade_events.jsonl 로 흘리는지 검증. 관리·청산(S2)·observe 배선(S3)은 별 슬라이스.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

import pytest

from engine.exit_attribution.journal_writer import TRADE_EVENTS_LOG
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
    path = tmp_path / TRADE_EVENTS_LOG
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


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
