"""Position identity primitives — (symbol, strategy_id) composite key (F2).

WHY THIS EXISTS (neutral SSOT for BOTH shadow and live identity):
포지션 정체성 = ``(symbol, strategy_id)`` 복합키다. shadow book(``shadow_lifecycle``)과 live
order loop(``order_loop``/``position_store``)이 **같은 키 규약**을 쓰되, live 가 shadow 모듈을
import 하지 않도록(단방향 의존·프로세스 경계 정합) 키 primitive 를 이 중립 경량 모듈로 승격했다.
로직은 무변(shadow ③-a 에서 byte-identical 이동) — shadow_lifecycle 은 이 함수들을 re-export 한다.

한 종목이 서로 다른 setup(전략)으로 별개 트레이드를 갖는 공존 배관의 substrate. **거동은
byte-identical**: 오늘은 symbol 당 최대 1 setup 이므로 (symbol, strategy_id) ↔ symbol 이 1:1
(``_..._key_for_symbol`` resolver 가 유일 키 해석). dedup 은 여전히 symbol 단위(공존 개방은 후속).
구분자 '|' 는 KR 6자리 종목코드(숫자)·US 종목(영숫자)·strategy_id(``S\\d+_\\w+``) 어디에도 없어 무충돌.
"""
from __future__ import annotations

_POSITION_KEY_SEP = "|"


def make_position_key(symbol: str, strategy_id: str) -> str:
    """(symbol, strategy_id) → 복합키 문자열. strategy_id 는 non-empty 보장(호출부 게이트 =
    좀비 차단·strategy None 포지션은 진입 거부). JSON 키로 그대로 직렬화(tuple↔str 인코딩 불요)."""
    return f"{symbol}{_POSITION_KEY_SEP}{strategy_id}"


def split_position_key(key: str) -> tuple[str, str]:
    """복합키 → (symbol, strategy_id). 첫 '|' 로 분할 — strategy_id 는 밑줄(``S04_swing_breakout``)을
    포함할 수 있으나 '|' 는 없으므로 symbol(구분자 이전)은 정확 복원. 구분자 부재(구 symbol-단독 키
    복원 경로가 아닌 오염값)면 strategy_id 빈 문자열(호출부가 판별)."""
    sym, sep, strat = key.partition(_POSITION_KEY_SEP)
    return (sym, strat) if sep else (key, "")


def symbol_of_key(key: str) -> str:
    """복합키에서 symbol 축만 추출(dedup·라우팅용). 구분자 부재면 key 자체가 symbol(방어)."""
    return key.partition(_POSITION_KEY_SEP)[0]
