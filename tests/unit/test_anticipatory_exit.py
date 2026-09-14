"""S0D-D1 (flow/13) — 선제 손절 순수 판정기 (evaluate_anticipatory_exit).

2 core gate(지속 이탈 confirm_polls + 거래량 rvol). 구조 붕괴 확정 시 실제 스톱 前 청산.
반대 증거(조기청산=승자 절단) 대비 보수적 게이트 + 발화 여부는 cohort 가 판정.
"""
from __future__ import annotations

import math

import pytest

from stockbot.position.anticipatory_exit import (
    AnticipatoryParams,
    AnticipatoryState,
    evaluate_anticipatory_exit,
)

_P = AnticipatoryParams()  # confirm_polls=3, rvol_min=1.5, enabled=True


def _run(prices, rvols, *, structure_lo=100.0, params=_P, state=None):
    """관측 시퀀스를 순차 적용, 마지막 (exit, state, reason) 반환."""
    s = state or AnticipatoryState()
    out = (False, s, "init")
    for px, rv in zip(prices, rvols, strict=True):
        exit_, s, reason = evaluate_anticipatory_exit(
            s, price=px, structure_lo=structure_lo, raw_rvol=rv, params=params
        )
        out = (exit_, s, reason)
    return out


# --------------------------------------------------------------- 발화(EXIT)
def test_sustained_breach_with_volume_exits():
    # 깨끗한 일방 붕괴: 3연속 구조레벨(100) 아래 + rvol 2.0 → EXIT(3번째 관측).
    exit_, s, reason = _run([99, 98, 97], [2.0, 2.0, 2.0])
    assert exit_ is True and reason == "anticipatory_stop"
    assert s.below_streak == 3 and s.breach_count == 1


def test_exits_exactly_at_confirm_polls():
    # 2폴까지 HOLD, 3폴째 EXIT(경계).
    assert _run([99, 98], [2.0, 2.0])[0] is False
    assert _run([99, 98, 97], [2.0, 2.0, 2.0])[0] is True


# --------------------------------------------------------------- HOLD (조기청산 방지)
def test_single_wick_holds():
    # 틱 꼬리 1회 이탈 → streak 1 < 3 → HOLD.
    exit_, s, reason = _run([99], [2.0])
    assert exit_ is False and reason == "breach_not_sustained" and s.below_streak == 1


def test_no_volume_drift_holds():
    # 지속 이탈이나 거래량 미달(rvol 1.0 < 1.5) → HOLD(무거래량 표류 하락 제외).
    exit_, _, reason = _run([99, 98, 97], [1.0, 1.0, 1.0])
    assert exit_ is False and reason == "rvol_below_min"


def test_recovery_resets_streak():
    # 이탈→회복(지지 방어)→재이탈: streak 리셋되어 재축적 필요. breach_count 는 누적(측정).
    exit_, s, _ = _run([99, 98, 101, 99, 98], [2.0, 2.0, 2.0, 2.0, 2.0])
    assert exit_ is False and s.below_streak == 2  # 회복 후 2폴만 재축적
    assert s.breach_count == 2  # 2번 breach(측정용)


def test_rvol_unavailable_holds():
    # rvol None/NaN(피드 결손) → 거래량 게이트 불가 → 보수적 HOLD(이탈 카운트는 유지).
    for bad in (None, float("nan")):
        exit_, s, reason = _run([99, 98, 97], [bad, bad, bad])
        assert exit_ is False and reason == "rvol_unavailable" and s.below_streak == 3


def test_no_structure_level_holds():
    # 구조 레벨 부재(structure_lo=None) → 미적용 HOLD(state 무변경).
    exit_, s, reason = evaluate_anticipatory_exit(
        AnticipatoryState(), price=97.0, structure_lo=None, raw_rvol=2.0, params=_P
    )
    assert exit_ is False and reason == "no_structure_level" and s == AnticipatoryState()


def test_invalid_structure_level_holds():
    for bad in (0.0, -100.0, float("nan"), float("inf")):
        exit_, _, reason = evaluate_anticipatory_exit(
            AnticipatoryState(), price=97.0, structure_lo=bad, raw_rvol=2.0, params=_P
        )
        assert exit_ is False and reason == "no_structure_level"


def test_invalid_price_holds():
    for bad in (0.0, -1.0, float("nan"), float("inf")):
        exit_, _, reason = evaluate_anticipatory_exit(
            AnticipatoryState(), price=bad, structure_lo=100.0, raw_rvol=2.0, params=_P
        )
        assert exit_ is False and reason == "invalid_price"


def test_disabled_holds():
    p = AnticipatoryParams(enabled=False)
    exit_, s, reason = _run([99, 98, 97], [2.0, 2.0, 2.0], params=p)
    assert exit_ is False and reason == "disabled" and s == AnticipatoryState()


def test_price_above_structure_holds_and_resets():
    # 구조 레벨 위(방어 성공) → HOLD·streak 0.
    exit_, s, _reason = evaluate_anticipatory_exit(
        AnticipatoryState(below_streak=2, was_below=True),
        price=101.0, structure_lo=100.0, raw_rvol=2.0, params=_P,
    )
    assert exit_ is False and s.below_streak == 0 and s.was_below is False


# --------------------------------------------------------------- state 직렬화
def test_state_roundtrip():
    s = AnticipatoryState(below_streak=2, breach_count=3, was_below=True)
    assert AnticipatoryState.from_dict(s.to_dict()) == s
    assert AnticipatoryState.from_dict(None) == AnticipatoryState()


def test_params_validation():
    with pytest.raises(ValueError):
        AnticipatoryParams(confirm_polls=0)
    with pytest.raises(ValueError):
        AnticipatoryParams(rvol_min=0.0)
    with pytest.raises(ValueError):
        AnticipatoryParams(rvol_min=math.nan)


# ================================================================= shadow 통합 (consider_anticipatory)
from datetime import UTC, datetime  # noqa: E402

from stockbot.app.runtime.shadow_lifecycle import ShadowBook  # noqa: E402
from stockbot.shared.contracts.candidate_schema import (  # noqa: E402
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot  # noqa: E402
from stockbot.shared.quant.risk_sizer import SizingParams  # noqa: E402
from stockbot.shared.utils.time_utils import market_trading_date  # noqa: E402

from ._shadow_keys import _has_pos, _pos  # noqa: E402

_NOW = datetime(2026, 7, 6, 5, 0, 0, tzinfo=UTC)


def _orb_cand(symbol="005930", orb_low=70000.0):
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, orb_low=orb_low),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=68000.0, scenario_target=80000.0,
    )


def _shadow_book(tmp_path, **kw):
    return ShadowBook(
        tmp_path, run_id="counterfactual-20260706-antic",
        session_date=market_trading_date("KR", _NOW), sizing_params=SizingParams(), **kw,
    )


def _snap(symbol, price):
    return PriceSnapshot(symbol=symbol, ts_iso="2026-07-06T05:00:00+00:00", price=price)


def _enter_orb(book, symbol="005930", orb_low=70000.0):
    # 진입가 72000·ATR 300 → structure_stop=orb_low → Position.structure_lo=orb_low.
    ok = book.consider_entry(
        _orb_cand(symbol, orb_low), _snap(symbol, 72000.0), would_trigger=True, now=_NOW,
        atr=300.0, structure_stop=orb_low,
    )
    assert ok
    assert _pos(book, symbol).position.structure_lo == orb_low


def test_shadow_anticipatory_stashes_structure_lo(tmp_path):
    book = _shadow_book(tmp_path)
    _enter_orb(book)  # structure_lo=70000 stash 확인은 _enter_orb 내부 assert


def test_shadow_anticipatory_fires_on_confirmed_breakdown(tmp_path):
    book = _shadow_book(tmp_path)
    _enter_orb(book, orb_low=70000.0)  # stop = 70000-0.4*300 = 69880
    # 관측가 69900 < structure_lo(70000)이나 > stop(69880) = band. 3연속 + rvol 2.0 → 선제청산.
    for _ in range(3):
        book.consider_anticipatory("005930", _snap("005930", 69900.0), 2.0, now=_NOW)
    assert not _has_pos(book, "005930")  # ANTICIPATORY_STOP 청산됨


def test_shadow_anticipatory_holds_single_wick(tmp_path):
    book = _shadow_book(tmp_path)
    _enter_orb(book)
    book.consider_anticipatory("005930", _snap("005930", 69900.0), 2.0, now=_NOW)  # 1폴만
    assert _has_pos(book, "005930")
    assert _pos(book, "005930").anticipatory.below_streak == 1


def test_shadow_anticipatory_holds_without_volume(tmp_path):
    book = _shadow_book(tmp_path)
    _enter_orb(book)
    for _ in range(3):
        book.consider_anticipatory("005930", _snap("005930", 69900.0), 1.0, now=_NOW)  # rvol<1.5
    assert _has_pos(book, "005930")  # 무거래량 → HOLD


def test_shadow_anticipatory_inert_without_structure_lo(tmp_path):
    # 비-S01(structure_stop 없음) → Position.structure_lo=None → 선제손절 영구 미적용.
    book = _shadow_book(tmp_path)
    cand = CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11, scenario_entry=72000.0, scenario_stop=68000.0, scenario_target=80000.0,
    )
    assert book.consider_entry(cand, _snap("000660", 72000.0), would_trigger=True, now=_NOW, atr=300.0)
    assert _pos(book, "000660").position.structure_lo is None
    for _ in range(5):
        book.consider_anticipatory("000660", _snap("000660", 60000.0), 5.0, now=_NOW)
    assert _has_pos(book, "000660")  # 미적용


def test_shadow_anticipatory_state_persists_across_restart(tmp_path):
    book = _shadow_book(tmp_path)
    _enter_orb(book)
    for _ in range(2):  # streak 2 축적(아직 미발화)
        book.consider_anticipatory("005930", _snap("005930", 69900.0), 2.0, now=_NOW)
    assert _pos(book, "005930").anticipatory.below_streak == 2
    # 재시작: 새 book 이 shadow_book.json 복원
    book2 = _shadow_book(tmp_path)
    assert _pos(book2, "005930").anticipatory.below_streak == 2  # 카운터 생존
    # 3폴째 → 발화
    book2.consider_anticipatory("005930", _snap("005930", 69900.0), 2.0, now=_NOW)
    assert not _has_pos(book2, "005930")


def test_shadow_structure_lo_guard_drops_level_at_or_above_entry(tmp_path):
    """S02 검수 MAJOR-1 가드(2026-07-05): 동결 레벨 >= entry(예: stale 스캔시점 vwap 위에서
    라이브 진입)면 structure_lo 미운반 — 진입 첫 폴부터 breach 축적되는 즉발 오청산 차단."""
    book = _shadow_book(tmp_path)
    ok = book.consider_entry(
        _orb_cand("005930", 73000.0), _snap("005930", 72000.0), would_trigger=True, now=_NOW,
        atr=300.0, structure_stop=73000.0,  # 레벨(73000) > 진입가(72000) — stale 동결 병리 형상
    )
    assert ok
    assert _pos(book, "005930").position.structure_lo is None  # 가드가 미운반
    # anticipatory 는 structure 부재로 영구 HOLD(오청산 없음)
    for _ in range(5):
        book.consider_anticipatory("005930", _snap("005930", 71000.0), 2.0, now=_NOW)
    assert _has_pos(book, "005930")
