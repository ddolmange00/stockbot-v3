"""F2 슬라이스 ③-b — shadow 복수 setup 공존 (dedup 완화 + 종목 합산 cap + 복수 순회).

③-a(복합키 재키잉)가 남긴 V-3 숙제("resolver 1:1 전제 제거 — 첫 매치만 반환 → 나머지 포지션 관리
누락 = 스톱 불발")를 해소한다. 종목 충돌 = **공존**(같은 symbol 이 서로 다른 setup=전략으로 별개 포지션)
+ **종목 합산 노출 cap**(§7-269). live 무접촉(shadow-only).

증명(임무 의무):
  ⓐ 공존: day setup + swing setup 동시 진입·각각 독립 관리·한쪽 스톱이 다른 쪽 무영향.
  ⓑ 차단 유지: 같은 (symbol, strategy) 2번째 거부 · 종목 cap 초과 시 2번째 setup 거부.
  ⓒ 결정론: setup 진입 순서 = PLAYBOOK_ORDER(vote 순서 뒤집어도 동일 출력).
  ⓓ 관리 무누락: 2 포지션 모두 매 틱 관리 평가(첫 매치 누락 회귀).
  ⓔ persist/restore: 공존 book 왕복 무손실.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import (
    ShadowBook,
    make_position_key,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-ab12"
_RUN_ID_2 = "counterfactual-20260626020000-cd34"
_BOOK_FILE = "shadow_book.json"

# INTRADAY_ORB → S01_orb(DAY) · SWING_BREAKOUT → S04_swing_breakout(SWING)
_DAY_PB = "INTRADAY_ORB"
_SWING_PB = "SWING_BREAKOUT"
_DAY_STRAT = "S01_orb"
_SWING_STRAT = "S04_swing_breakout"


def _cand(
    symbol: str = "005930",
    *,
    allowed_playbooks: tuple[str, ...] = (_DAY_PB,),
    style: str | None = None,
    scenario_stop: float | None = 70000.0,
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
        market_cap_krw=market_cap_krw, style=style,
        scenario_entry=72000.0, scenario_stop=scenario_stop, scenario_target=scenario_target,
    )


def _snap(symbol: str = "005930", *, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path) -> ShadowBook:
    return ShadowBook(tmp_path, run_id=_RUN_ID)


# ------------------------------------------------------------------ ⓑ dedup 완화 = 공존 개방
def test_second_setup_same_symbol_different_strategy_coexists(tmp_path):
    """다른 strategy setup 은 같은 symbol 이라도 공존(dedup 은 (symbol, strategy) 단위)."""
    book = _book(tmp_path)
    # day setup(S01_orb)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_DAY_PB,
    ) is True
    # swing setup(S04_swing_breakout) — 같은 symbol, 다른 strategy → 공존해야
    assert book.consider_entry(
        _cand(allowed_playbooks=(_SWING_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_SWING_PB,
    ) is True
    assert make_position_key("005930", _DAY_STRAT) in book.positions
    assert make_position_key("005930", _SWING_STRAT) in book.positions
    assert len(book.positions) == 2


def test_same_symbol_same_strategy_second_still_blocked(tmp_path):
    """차단 유지: 같은 (symbol, strategy) 2번째는 여전히 거부(중복 포지션 방지)."""
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_DAY_PB,
    ) is True
    # 같은 setup(S01_orb) 재진입 → 거부
    assert book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72500.0),
        would_trigger=True, now=_NOW, setup_playbook=_DAY_PB,
    ) is False
    assert len(book.positions) == 1


def test_setup_playbook_none_uses_select_primary_byte_identical(tmp_path):
    """setup_playbook=None(구 caller/test) → select_primary_playbook 경로(하위호환·byte-identical)."""
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW,  # setup_playbook 미지정
    ) is True
    assert make_position_key("005930", _DAY_STRAT) in book.positions


def test_unregistered_setup_rejected_that_setup_only(tmp_path):
    """미등록 strategy setup 은 그 setup 만 거부 — 다른 setup 은 무영향(후보 전체 거부 아님)."""
    book = _book(tmp_path)
    # 정상 day setup 진입
    assert book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_DAY_PB,
    ) is True
    # 미등록 playbook setup → 거부(day setup 은 그대로 유지)
    assert book.consider_entry(
        _cand(allowed_playbooks=("UNKNOWN_PB",)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook="UNKNOWN_PB",
    ) is False
    assert make_position_key("005930", _DAY_STRAT) in book.positions
    assert len(book.positions) == 1


# ------------------------------------------------------------------ ⓑ 종목 합산 노출 cap
def _sized_book(tmp_path, *, max_position_pct: float = 20.0) -> ShadowBook:
    """sizer 주입 book(nominal equity 있음 → 종목 cap 활성). max_position_pct = 종목 합산 cap.

    equity = risk_budget(100k) * 100 / risk_per_trade_pct(0.5) = 20M. atr=500·micro tier atr_mult 2.5 →
    stop = 72000 - 1250 = 70750(width 1.74% < DAY cap 3%). per_share_risk 1250·risk_amount 100k → qty=80·
    notional 5.76M. cap = max_position_pct% x 20M."""
    return ShadowBook(
        tmp_path, run_id=_RUN_ID,
        sizing_params=SizingParams(risk_per_trade_pct=0.5, max_position_pct=max_position_pct),
    )


def test_symbol_notional_cap_blocks_second_setup(tmp_path):
    """종목 합산 노출 cap 초과 시 2번째 setup 거부(기존 포지션 notional + 신규 leg > cap)."""
    # 첫 notional 5.76M. cap 40% x 20M = 8M → 첫 진입 OK(5.76M < 8M), 2번째 합산 11.52M > 8M → 거부.
    book = _sized_book(tmp_path, max_position_pct=40.0)
    first = book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_DAY_PB,
    )
    assert first is True
    second = book.consider_entry(
        _cand(allowed_playbooks=(_SWING_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_SWING_PB,
    )
    assert second is False
    assert len(book.positions) == 1


def test_symbol_notional_cap_allows_when_room(tmp_path):
    """cap 여유 있으면 2번째 setup 공존 허용(cap 은 차단이 아니라 유계 — 정상 공존 불방해)."""
    # cap 80% x 20M = 16M → 두 setup 합산 11.52M < 16M → 공존.
    book = _sized_book(tmp_path, max_position_pct=80.0)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_DAY_PB,
    ) is True
    assert book.consider_entry(
        _cand(allowed_playbooks=(_SWING_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_SWING_PB,
    ) is True
    assert len(book.positions) == 2


# ------------------------------------------------------------------ ⓓ 관리 무누락(V-3 숙제)
def _coexist(tmp_path) -> ShadowBook:
    book = _book(tmp_path)
    # day setup: stop 70000(2.78% < DAY cap 3%·RR=(80000-72000)/2000=4.0 >= 2.0). swing setup: 독립 stop 68000
    # (별개 스톱 검증용) → style=SWING(8% cap 허용) + target 92000(RR=(92000-72000)/4000=5.0 >= 3.0).
    book.consider_entry(
        _cand(allowed_playbooks=(_DAY_PB,), scenario_stop=70000.0), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_DAY_PB,
    )
    book.consider_entry(
        _cand(allowed_playbooks=(_SWING_PB,), style="SWING",
              scenario_stop=68000.0, scenario_target=92000.0),
        _snap(price=72000.0), would_trigger=True, now=_NOW, setup_playbook=_SWING_PB,
    )
    return book


def test_both_coexisting_positions_managed_each_tick(tmp_path):
    """관리 무누락: 같은 symbol 2 포지션 모두 매 틱 관리(high_water 갱신) — 첫 매치 누락 회귀."""
    book = _coexist(tmp_path)
    day_key = make_position_key("005930", _DAY_STRAT)
    swing_key = make_position_key("005930", _SWING_STRAT)
    # HOLD·상승 관측 → 두 포지션 모두 high_water 갱신돼야(둘 다 관리 평가됨을 입증)
    book.consider_manage_key(day_key, _snap(price=78000.0), now=_NOW)
    book.consider_manage_key(swing_key, _snap(price=78000.0), now=_NOW)
    assert book.positions[day_key].position.high_water_price >= 78000.0
    assert book.positions[swing_key].position.high_water_price >= 78000.0


def test_one_setup_stop_hit_leaves_other_untouched(tmp_path):
    """한쪽 스톱 발화가 다른 쪽 무영향(독립 스톱): day stop(70000) hit → day 청산·swing 보존."""
    book = _coexist(tmp_path)
    day_key = make_position_key("005930", _DAY_STRAT)
    swing_key = make_position_key("005930", _SWING_STRAT)
    # 69000 관측: day stop(70000) hit → day 완전청산. swing stop(68000) 미hit → 보존.
    book.consider_manage_key(day_key, _snap(price=69000.0), now=_NOW)
    book.consider_manage_key(swing_key, _snap(price=69000.0), now=_NOW)
    assert day_key not in book.positions      # day 청산
    assert swing_key in book.positions        # swing 독립 생존
    assert book.positions[swing_key].position.qty_open >= 1


def test_position_keys_yields_all_composite_keys(tmp_path):
    """resolver 다중화: position_keys() 는 복합키 전부(공존 포함) 순회 축을 준다."""
    book = _coexist(tmp_path)
    assert set(book.position_keys()) == {
        make_position_key("005930", _DAY_STRAT),
        make_position_key("005930", _SWING_STRAT),
    }


# ------------------------------------------------------------------ ⓒ 결정론(PLAYBOOK_ORDER)
def test_setup_enumeration_deterministic_under_vote_reversal():
    """불변식 ①: eligible setup 순회 = PLAYBOOK_ORDER canonical — allowed_playbooks 순서 뒤집어도 동일."""
    from stockbot.app.runtime.observe_loop import _eligible_setup_playbooks
    forward = _eligible_setup_playbooks(_cand(allowed_playbooks=(_DAY_PB, _SWING_PB)))
    reversed_ = _eligible_setup_playbooks(_cand(allowed_playbooks=(_SWING_PB, _DAY_PB)))
    assert forward == reversed_  # vote/등록 순서 무관 동일 출력(결정론 계약)
    assert forward == [_DAY_PB, _SWING_PB]  # INTRADAY_ORB(canonical 앞) → SWING_BREAKOUT


def test_setup_enumeration_skips_unregistered_and_dups():
    """미등록 playbook 은 제외(그 setup 만)·같은 strategy 로 해석되는 playbook 은 한 번만."""
    from stockbot.app.runtime.observe_loop import _eligible_setup_playbooks
    out = _eligible_setup_playbooks(
        _cand(allowed_playbooks=("UNKNOWN_PB", _DAY_PB, _SWING_PB))
    )
    assert out == [_DAY_PB, _SWING_PB]  # UNKNOWN_PB 제외·나머지 canonical 순


# ------------------------------------------------------------------ ⓔ persist/restore 왕복
def test_coexisting_book_persist_restore_roundtrip(tmp_path):
    """공존 book(같은 symbol 2 복합키) persist → restore 무손실 왕복."""
    book1 = _coexist(tmp_path)
    day_key = make_position_key("005930", _DAY_STRAT)
    swing_key = make_position_key("005930", _SWING_STRAT)
    day_tid = book1.positions[day_key].trade_id
    swing_tid = book1.positions[swing_key].trade_id
    # 저장 JSON 이 2 복합키를 담았나
    data = json.loads((tmp_path / _BOOK_FILE).read_text(encoding="utf-8"))
    assert day_key in data["positions"]
    assert swing_key in data["positions"]
    # 재시작 복원 무손실
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert day_key in book2.positions
    assert swing_key in book2.positions
    assert book2.positions[day_key].trade_id == day_tid
    assert book2.positions[swing_key].trade_id == swing_tid
