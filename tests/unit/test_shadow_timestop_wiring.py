"""S0D M-7 — shadow(consider_manage) time-stop 배선 + 세션 카운트 + D7 영속 round-trip.

bars_held = 관측된 서로 다른 KR trading_date 수 - 1(진입일=bar 0). 5봉(stall_bars) 넘기고 dead money
(MFE < min_mfe)면 FULL_EXIT time_stop → TRADE_CLOSED(ExitReason.TIME_STOP). 진입가 72000·stop 70000·
R 2000 fixture(_cand). dead money 유지 = price ∈ (stop, entry] 로 high_water 정체(MFE 0).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from trade.learn.exit_attribution import trade_event_partition_paths
from trade.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from trade.shared.contracts.feed_models import PriceSnapshot

from engine.orchestration.runtime.shadow_lifecycle import DEFAULT_SHADOW_RISK_BUDGET_KRW, ShadowBook

from ._shadow_keys import _has_pos, _pos

_RUN_ID = "counterfactual-20260627010000-ts01"
_TS = "2026-06-27T01:00:00+00:00"


def _cand(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _snap(price: float = 71000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol="005930", ts_iso=_TS, price=price)


def _kst_10am(y: int, m: int, d: int) -> datetime:
    """KST 10:00 = UTC 01:00 그날."""
    return datetime(y, m, d, 1, 0, 0, tzinfo=UTC)


def _events(tmp_path) -> list[dict]:
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    return out


def test_bars_held_counts_distinct_sessions_and_fires_time_stop(tmp_path):
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    entry_now = _kst_10am(2026, 6, 27)
    assert book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=entry_now) is True

    # 진입일(6/27) = bar 0(첫 관측). bars_held = len(seen)-1(진입일 이후 완료 세션 수). stall_bars 5 →
    # 진입일 뒤 5 세션 완료 = 6번째 distinct 관측일에 발화. dead money(price ∈ (70000,72000], high_water
    # 정체 72000 → MFE 0 < 0.5). 6/27,29,30,7/1,2 = 5 distinct(bars_held 4) → 여전히 held.
    for y, m, d in [(2026, 6, 27), (2026, 6, 29), (2026, 6, 30), (2026, 7, 1), (2026, 7, 2)]:
        book.consider_manage("005930", _snap(71000.0), now=_kst_10am(y, m, d))
        assert _has_pos(book, "005930"), f"still held at {y}-{m}-{d} (bars_held < stall)"

    # 6번째 distinct 세션(7/3) → bars_held 5 >= stall 5 → time_stop FULL_EXIT.
    book.consider_manage("005930", _snap(71000.0), now=_kst_10am(2026, 7, 3))
    assert not _has_pos(book, "005930")  # 청산됨

    evs = _events(tmp_path)
    closed = [e for e in evs if e["event_type"] == "TRADE_CLOSED"]
    assert closed, "TRADE_CLOSED emitted"
    assert closed[-1]["payload"]["exit_reason"] == "TIME_STOP"
    exit_sig = [e for e in evs if e["event_type"] == "EXIT_SIGNAL"]
    assert exit_sig and exit_sig[-1]["payload"]["reason"] == "time_stop"


def test_intraday_ticks_same_session_do_not_advance_bars(tmp_path):
    # 같은 날 여러 틱 = 같은 trading_date → bars_held 0 유지 → time_stop 발화 안 함(세션-일 단위).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    now = _kst_10am(2026, 6, 27)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=now)
    for _ in range(20):  # 같은 날 20 틱
        book.consider_manage("005930", _snap(71000.0), now=now)
    assert _has_pos(book, "005930")  # 여전히 held(하루=1 세션)
    assert _pos(book, "005930").seen_trading_dates == {"2026-06-27"}


def test_seen_trading_dates_survives_persist_restore(tmp_path):
    # D7 round-trip: 5 세션(bars_held 4) 관측 후 재시작 → seen_trading_dates 복원 → 6번째 세션 발화.
    _five = {"2026-06-27", "2026-06-29", "2026-06-30", "2026-07-01", "2026-07-02"}
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 27))
    for y, m, d in [(2026, 6, 27), (2026, 6, 29), (2026, 6, 30), (2026, 7, 1), (2026, 7, 2)]:
        book.consider_manage("005930", _snap(71000.0), now=_kst_10am(y, m, d))
    assert _pos(book, "005930").seen_trading_dates == _five

    # 새 book = 재시작(같은 dir → _restore). seen 복원 확인.
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert _has_pos(book2, "005930")
    assert _pos(book2, "005930").seen_trading_dates == _five
    # 6번째 세션 → bars_held 5 → time_stop.
    book2.consider_manage("005930", _snap(71000.0), now=_kst_10am(2026, 7, 3))
    assert not _has_pos(book2, "005930")
