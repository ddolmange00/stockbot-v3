"""F2 테스트 헬퍼 — shadow book 복합키(symbol x strategy_id) ↔ symbol 다리.

book 3딕셔너리가 ``(symbol, strategy_id)`` 복합키로 재키잉된 뒤, 기존 테스트들이 symbol 로 조회하던
곳을 book 의 런타임 resolver 로 유일 복합키를 해석해 접근한다(오늘 종목당 1이라 유일). 이 모듈이 그
공통 헬퍼(파일마다 중복 정의 방지·DRY). 프로덕션 코드는 접촉하지 않는다(테스트 전용 어댑터).
"""
from __future__ import annotations

from stockbot.app.runtime.shadow_lifecycle import make_position_key


def _pos(book, sym="005930"):
    """이 symbol 의 유일 position ShadowPosition(없으면 None). 값 접근용(caller 가 .position 등 체이닝)."""
    key = book._pos_key_for_symbol(sym)
    return book.positions[key] if key is not None else None


def _pend(book, sym="005930"):
    """이 symbol 의 유일 무장 PendingLimit(없으면 None)."""
    key = book._pending_key_for_symbol(sym)
    return book.pending_limits[key] if key is not None else None


def _plan(book, sym="005930"):
    """이 symbol 의 유일 진행 ShadowPlan(없으면 None)."""
    key = book._plan_key_for_symbol(sym)
    return book.plans[key] if key is not None else None


def _has_pos(book, sym="005930"):
    return book._pos_key_for_symbol(sym) is not None


def _has_pend(book, sym="005930"):
    return book._pending_key_for_symbol(sym) is not None


def _has_plan(book, sym="005930"):
    return book._plan_key_for_symbol(sym) is not None


def _jk(sym="005930", strat="S04_swing_breakout"):
    """persist JSON 의 복합키(신 포맷). 기본 = SWING_BREAKOUT → S04_swing_breakout(_cand 기본)."""
    return make_position_key(sym, strat)
