"""공존 live 슬라이스 A 테스트 헬퍼 — managed/ledger 복합키(symbol x strategy_id) ↔ symbol 다리.

order_loop 의 managed·ledger.open_buys·ladder_triggers·anticipatory·seen_trading_dates 가
``(symbol, strategy_id)`` 복합키로 재키잉된 뒤, 기존 테스트들이 symbol 로 조회하던 곳을 이 resolver 로
유일 복합키를 해석해 접근한다(오늘 종목당 1 setup 이라 유일 — shadow ``_shadow_keys`` 의 live 대응).
파일마다 중복 정의 방지·DRY. 프로덕션 코드는 접촉하지 않는다(테스트 전용 어댑터).

pyramid_add_markers·ladder_leg2_markers·staleness·last_price·naked_ticks 등은 symbol-keyed 유지라
그 조회는 이 헬퍼가 필요 없다(직접 symbol 키).
"""
from __future__ import annotations

from stockbot.position.keys import symbol_of_key


def key_for(mapping: dict, sym: str) -> str | None:
    """이 symbol 의 유일 복합키(없으면 None). managed/open_buys/ladder_triggers/anticipatory/
    seen_trading_dates 처럼 (symbol, strategy_id) 복합키로 재키잉된 dict 에서 symbol 로 조회."""
    for key in mapping:
        if symbol_of_key(key) == sym:
            return key
    return None


def has(mapping: dict, sym: str) -> bool:
    """이 symbol 에 대한 엔트리 존재 여부(복합키 dict)."""
    return key_for(mapping, sym) is not None


def get(mapping: dict, sym: str):
    """이 symbol 의 유일 값(없으면 None). caller 가 .qty_open 등 체이닝."""
    key = key_for(mapping, sym)
    return mapping[key] if key is not None else None
