"""F2 슬라이스 ③-b — shadow 복수 setup 공존 (dedup 완화 + 종목 합산 cap + 복수 순회).

③-a(복합키 재키잉)가 남긴 V-3 숙제("resolver 1:1 전제 제거 — 첫 매치만 반환 → 나머지 포지션 관리
누락 = 스톱 불발")를 해소한다. 종목 충돌 = **공존**(같은 symbol 이 서로 다른 setup=전략으로 별개 포지션)
+ **종목 합산 노출 cap**(§7-269). live 무접촉(shadow-only).

증명(임무 의무):
  ⓐ 공존: setup A + setup B 동시 진입·각각 독립 관리·한쪽 스톱이 다른 쪽 무영향.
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

# STR-3(2026-09-15): 공존 축 = 생존 스윙 7행 중 서로 다른 두 setup.
# SWING_BREAKOUT → S04_swing_breakout · EVENT_CONTINUATION → S08_event_continuation
_A_PB = "SWING_BREAKOUT"
_B_PB = "EVENT_CONTINUATION"
_A_STRAT = "S04_swing_breakout"
_B_STRAT = "S08_event_continuation"


def _cand(
    symbol: str = "005930",
    *,
    allowed_playbooks: tuple[str, ...] = (_A_PB,),
    style: str | None = None,
    scenario_stop: float | None = 70000.0,
    scenario_target: float | None = 80000.0,
    market_cap_krw: float | None = 5.0e11,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=allowed_playbooks,
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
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
    # setup A(S04_swing_breakout)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_A_PB,
    ) is True
    # setup B(S08_event_continuation) — 같은 symbol, 다른 strategy → 공존해야
    assert book.consider_entry(
        _cand(allowed_playbooks=(_B_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_B_PB,
    ) is True
    assert make_position_key("005930", _A_STRAT) in book.positions
    assert make_position_key("005930", _B_STRAT) in book.positions
    assert len(book.positions) == 2


def test_same_symbol_same_strategy_second_still_blocked(tmp_path):
    """차단 유지: 같은 (symbol, strategy) 2번째는 여전히 거부(중복 포지션 방지)."""
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_A_PB,
    ) is True
    # 같은 setup(S04_swing_breakout) 재진입 → 거부
    assert book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72500.0),
        would_trigger=True, now=_NOW, setup_playbook=_A_PB,
    ) is False
    assert len(book.positions) == 1


def test_setup_playbook_none_uses_select_primary_byte_identical(tmp_path):
    """setup_playbook=None(구 caller/test) → select_primary_playbook 경로(하위호환·byte-identical)."""
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW,  # setup_playbook 미지정
    ) is True
    assert make_position_key("005930", _A_STRAT) in book.positions


def test_unregistered_setup_rejected_that_setup_only(tmp_path):
    """미등록 strategy setup 은 그 setup 만 거부 — 다른 setup 은 무영향(후보 전체 거부 아님)."""
    book = _book(tmp_path)
    # 정상 setup A 진입
    assert book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_A_PB,
    ) is True
    # 미등록 playbook setup → 거부(setup A 는 그대로 유지)
    assert book.consider_entry(
        _cand(allowed_playbooks=("UNKNOWN_PB",)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook="UNKNOWN_PB",
    ) is False
    assert make_position_key("005930", _A_STRAT) in book.positions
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
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_A_PB,
    )
    assert first is True
    second = book.consider_entry(
        _cand(allowed_playbooks=(_B_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_B_PB,
    )
    assert second is False
    assert len(book.positions) == 1


def test_symbol_notional_cap_allows_when_room(tmp_path):
    """cap 여유 있으면 2번째 setup 공존 허용(cap 은 차단이 아니라 유계 — 정상 공존 불방해)."""
    # cap 80% x 20M = 16M → 두 setup 합산 11.52M < 16M → 공존.
    book = _sized_book(tmp_path, max_position_pct=80.0)
    assert book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_A_PB,
    ) is True
    assert book.consider_entry(
        _cand(allowed_playbooks=(_B_PB,)), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, setup_playbook=_B_PB,
    ) is True
    assert len(book.positions) == 2


# ------------------------------------------------------------------ ⓓ 관리 무누락(V-3 숙제)
def _coexist(tmp_path) -> ShadowBook:
    book = _book(tmp_path)
    # setup A: stop 70000(2.78% 손절폭·RR=(80000-72000)/2000=4.0). setup B: 독립 stop 68000
    # (별개 스톱 검증용) + target 92000(RR=(92000-72000)/4000=5.0).
    book.consider_entry(
        _cand(allowed_playbooks=(_A_PB,), scenario_stop=70000.0), _snap(price=72000.0),
        would_trigger=True, now=_NOW, setup_playbook=_A_PB,
    )
    book.consider_entry(
        _cand(allowed_playbooks=(_B_PB,), style="SWING",
              scenario_stop=68000.0, scenario_target=92000.0),
        _snap(price=72000.0), would_trigger=True, now=_NOW, setup_playbook=_B_PB,
    )
    return book


def test_both_coexisting_positions_managed_each_tick(tmp_path):
    """관리 무누락: 같은 symbol 2 포지션 모두 매 틱 관리(high_water 갱신) — 첫 매치 누락 회귀."""
    book = _coexist(tmp_path)
    a_key = make_position_key("005930", _A_STRAT)
    b_key = make_position_key("005930", _B_STRAT)
    # HOLD·상승 관측 → 두 포지션 모두 high_water 갱신돼야(둘 다 관리 평가됨을 입증)
    book.consider_manage_key(a_key, _snap(price=78000.0), now=_NOW)
    book.consider_manage_key(b_key, _snap(price=78000.0), now=_NOW)
    assert book.positions[a_key].position.high_water_price >= 78000.0
    assert book.positions[b_key].position.high_water_price >= 78000.0


def test_one_setup_stop_hit_leaves_other_untouched(tmp_path):
    """한쪽 스톱 발화가 다른 쪽 무영향(독립 스톱): A stop(70000) hit → A 청산·B 보존."""
    book = _coexist(tmp_path)
    a_key = make_position_key("005930", _A_STRAT)
    b_key = make_position_key("005930", _B_STRAT)
    # 69000 관측: A stop(70000) hit → A 완전청산. B stop(68000) 미hit → 보존.
    book.consider_manage_key(a_key, _snap(price=69000.0), now=_NOW)
    book.consider_manage_key(b_key, _snap(price=69000.0), now=_NOW)
    assert a_key not in book.positions      # A 청산
    assert b_key in book.positions        # swing 독립 생존
    assert book.positions[b_key].position.qty_open >= 1


def test_position_keys_yields_all_composite_keys(tmp_path):
    """resolver 다중화: position_keys() 는 복합키 전부(공존 포함) 순회 축을 준다."""
    book = _coexist(tmp_path)
    assert set(book.position_keys()) == {
        make_position_key("005930", _A_STRAT),
        make_position_key("005930", _B_STRAT),
    }


# ------------------------------------------------------------------ ⓒ 결정론(PLAYBOOK_ORDER)
def test_setup_enumeration_deterministic_under_vote_reversal():
    """불변식 ①: eligible setup 순회 = PLAYBOOK_ORDER canonical — allowed_playbooks 순서 뒤집어도 동일."""
    from stockbot.app.runtime.observe_loop import _eligible_setup_playbooks
    forward = _eligible_setup_playbooks(_cand(allowed_playbooks=(_A_PB, _B_PB)))
    reversed_ = _eligible_setup_playbooks(_cand(allowed_playbooks=(_B_PB, _A_PB)))
    assert forward == reversed_  # vote/등록 순서 무관 동일 출력(결정론 계약)
    assert forward == [_A_PB, _B_PB]  # PLAYBOOK_ORDER canonical(SWING_BREAKOUT 앞)


def test_setup_enumeration_skips_unregistered_and_dups():
    """미등록 playbook 은 제외(그 setup 만)·같은 strategy 로 해석되는 playbook 은 한 번만."""
    from stockbot.app.runtime.observe_loop import _eligible_setup_playbooks
    out = _eligible_setup_playbooks(
        _cand(allowed_playbooks=("UNKNOWN_PB", _A_PB, _B_PB))
    )
    assert out == [_A_PB, _B_PB]  # UNKNOWN_PB 제외·나머지 canonical 순


# ------------------------------------------------------------------ ⓔ persist/restore 왕복
def test_coexisting_book_persist_restore_roundtrip(tmp_path):
    """공존 book(같은 symbol 2 복합키) persist → restore 무손실 왕복."""
    book1 = _coexist(tmp_path)
    a_key = make_position_key("005930", _A_STRAT)
    b_key = make_position_key("005930", _B_STRAT)
    day_tid = book1.positions[a_key].trade_id
    swing_tid = book1.positions[b_key].trade_id
    # 저장 JSON 이 2 복합키를 담았나
    data = json.loads((tmp_path / _BOOK_FILE).read_text(encoding="utf-8"))
    assert a_key in data["positions"]
    assert b_key in data["positions"]
    # 재시작 복원 무손실
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert a_key in book2.positions
    assert b_key in book2.positions
    assert book2.positions[a_key].trade_id == day_tid
    assert book2.positions[b_key].trade_id == swing_tid
