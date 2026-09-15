"""F2 슬라이스 ③-a — shadow 포지션 정체성 재키잉 (symbol → symbol x strategy_id).

내부 정체성만 복합키로 재키잉하되 **거동은 byte-identical**(같은 symbol 2번째 setup 여전히 차단·
dedup 은 symbol 단위) 을 검증. 후속 watcher 복수 순회·공존 개방이 올라탈 배관의 회귀 가드.

증명 4종(임무 의무):
  ⓐ 구 포맷 book(symbol 키) 파일 로드 → 신 키잉 무손실 복원(포지션 유실 0).
  ⓑ 같은 symbol 2번째 setup 여전히 차단(거동 보존·dedup 은 symbol 단위).
  ⓒ 복합키 하 strategy_id 각인·좀비 차단 불변식 유지.
  ⓓ 재키잉 후 기존 진입 → 청산 라이프사이클 시나리오 회귀(관측가 청산·book 제거).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import (
    ShadowBook,
    make_position_key,
)
from stockbot.position.keys import split_position_key
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-ab12"
_RUN_ID_2 = "counterfactual-20260626020000-cd34"
_BOOK_FILE = "shadow_book.json"


def _cand(
    symbol: str = "005930",
    *,
    allowed_playbooks: tuple[str, ...] = ("SWING_BREAKOUT",),
    scenario_stop: float | None = 70000.0,
    scenario_entry: float | None = 72000.0,
    scenario_target: float | None = 80000.0,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=allowed_playbooks,
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=scenario_entry, scenario_stop=scenario_stop, scenario_target=scenario_target,
    )


def _snap(symbol: str = "005930", *, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path) -> ShadowBook:
    return ShadowBook(tmp_path, run_id=_RUN_ID)


def _entered(tmp_path) -> ShadowBook:
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is True
    return book


# ------------------------------------------------------------------ key primitives
def test_make_and_split_position_key_roundtrip():
    key = make_position_key("005930", "S04_swing_breakout")
    assert key == "005930|S04_swing_breakout"
    assert split_position_key(key) == ("005930", "S04_swing_breakout")


def test_split_key_recovers_symbol_from_underscore_strategy():
    # strategy_id 는 밑줄 포함(S08_event_continuation) — 구분자는 첫 '|' 이므로 symbol 은 정확 복원.
    key = make_position_key("000660", "S08_event_continuation")
    assert split_position_key(key) == ("000660", "S08_event_continuation")


# ------------------------------------------------------------------ ⓒ 복합키 각인
def test_entry_stores_under_composite_key(tmp_path):
    """진입 포지션은 (symbol, strategy_id) 복합키로 저장(내부 정체성 = 복합)."""
    book = _entered(tmp_path)
    expected_key = make_position_key("005930", "S04_swing_breakout")
    assert expected_key in book.positions
    assert "005930" not in book.positions  # 구 symbol-단독 키는 더는 존재 안 함
    assert book.positions[expected_key].position.strategy_id == "S04_swing_breakout"


def test_has_symbol_reflects_symbol_level_dedup(tmp_path):
    book = _entered(tmp_path)
    assert book.has_symbol("005930") is True
    assert book.has_symbol("000660") is False


def test_open_symbols_yields_bare_symbols(tmp_path):
    """observe_loop 라우팅용 symbol iterator — 복합키가 아니라 bare symbol 을 준다(폴/조회 축)."""
    book = _entered(tmp_path)
    assert set(book.open_symbols()) == {"005930"}


# ------------------------------------------------------------------ ⓑ dedup(③-b 계승: setup 단위)
# ③-a 는 dedup 을 symbol 단위로 잡아 "같은 종목 2번째 setup 차단"을 검증했다. ③-b 가 공존을 개방하면서
# **차단 계약은 (symbol, strategy) 중복만**으로 좁혀졌다(§7 종목 충돌=공존). 여기서는 그 계승 불변식(같은
# setup=strategy 재진입 차단)을 검증 — 공존/종목 cap 자체는 test_shadow_multi_setup 에 별도 커버.
def test_same_symbol_same_setup_still_blocked(tmp_path):
    """계승 불변식: 같은 (symbol, strategy) 재진입은 여전히 차단(중복 포지션 방지)."""
    book = _entered(tmp_path)  # 005930 @ SWING_BREAKOUT(S04_swing_breakout) 진입
    # 같은 setup(S04_swing_breakout) 재진입 — (symbol, strategy) 중복이라 차단돼야.
    second = book.consider_entry(
        _cand(allowed_playbooks=("SWING_BREAKOUT",)),
        _snap(price=72500.0), would_trigger=True, now=_NOW,
    )
    assert second is False
    assert len(book.positions) == 1  # 여전히 1건(중복 setup 아님)


def test_same_symbol_same_setup_blocked_for_arm(tmp_path):
    """계승 불변식(ARM): 같은 (symbol, strategy) 2번째 무장도 차단."""
    from stockbot.entry.entry_decider import TriggerIntent
    book = _entered(tmp_path)  # 005930 @ S04_swing_breakout 진입
    armed = book.consider_entry(
        _cand(allowed_playbooks=("SWING_BREAKOUT",)),
        _snap(price=71500.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=71000.0,
    )
    assert armed is False
    assert book.pending_limits == {}


# ------------------------------------------------------------------ ⓒ 좀비 차단
def test_entry_rejected_when_strategy_unresolvable(tmp_path):
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand(allowed_playbooks=("UNKNOWN_PB",)), _snap(price=72000.0),
        would_trigger=True, now=_NOW,
    ) is False
    assert book.positions == {}


# ------------------------------------------------------------------ ⓓ 라이프사이클 회귀
def test_entry_then_stop_exit_lifecycle_under_composite_key(tmp_path):
    """재키잉 후 진입 → 청산(stop_hit) 라이프사이클 회귀: 관측가 청산 후 book(복합키) 제거."""
    book = _entered(tmp_path)
    key = make_position_key("005930", "S04_swing_breakout")
    assert key in book.positions
    # stop(70000) 이하 관측 → full exit
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    assert key not in book.positions
    assert book.positions == {}


def test_manage_resolves_symbol_to_composite_key(tmp_path):
    """consider_manage 는 symbol 만 받아 유일 복합키로 해석(1:1 오늘) — HOLD 시 high_water 갱신."""
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=78000.0), now=_NOW)  # HOLD·상승
    key = make_position_key("005930", "S04_swing_breakout")
    assert book.positions[key].position.high_water_price >= 78000.0


# ------------------------------------------------------------------ ⓐ 구 포맷 하위호환 복원
def test_restore_old_symbol_keyed_book_no_loss(tmp_path):
    """구 포맷(symbol 키) shadow_book.json 로드 → 신 복합키잉으로 무손실 복원(포지션 유실 0).

    구 파일은 positions 를 {"005930": {...}} 로 symbol-키했다. 재키잉 후에도 저장된 position.strategy_id
    에서 복합키를 재구성해 무손실 복원해야 한다(재시작 내구성·D7)."""
    book1 = _entered(tmp_path)  # 신 포맷 생성
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    # 저장은 신 포맷(복합키) — 저장된 키 확인.
    assert make_position_key("005930", "S04_swing_breakout") in data["positions"]
    rec = data["positions"][make_position_key("005930", "S04_swing_breakout")]
    # 구 포맷 시뮬: positions 를 symbol-단독 키로 재작성(구 봇이 쓴 파일 재현).
    data["positions"] = {"005930": rec}
    path.write_text(json.dumps(data), encoding="utf-8")
    # run B 재시작 복원 — 구 symbol 키를 저장된 strategy_id 로 복합키 재구성.
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    key = make_position_key("005930", "S04_swing_breakout")
    assert key in book2.positions  # 무손실 복원(복합키)
    assert "005930" not in book2.positions
    assert book2.positions[key].trade_id == book1.positions[key].trade_id
    assert book2.positions[key].position.entry_price == 72000.0


def test_restore_new_composite_keyed_book(tmp_path):
    """신 포맷(복합키) 저장 → 복원 왕복(정상 경로)."""
    book1 = _entered(tmp_path)
    key = make_position_key("005930", "S04_swing_breakout")
    tid = book1.positions[key].trade_id
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert key in book2.positions
    assert book2.positions[key].trade_id == tid


def test_restore_evicts_legacy_position_without_strategy_id(tmp_path):
    """strategy_id=None 레거시 포지션은 복원 시 evict(좀비 차단) — 복합키 재키잉 후에도 불변식 유지.

    strategy_id 가 None 이면 복합키를 구성할 수 없고(관리불가 좀비) evict 대상 — 복합키잉이 이 불변식을
    깨지 않는지 검증."""
    book1 = _book(tmp_path)
    assert book1.consider_entry(_cand("005930"), _snap("005930", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    assert book1.consider_entry(_cand("000660"), _snap("000660", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    # 레거시 시뮬: 000660 을 구 symbol-키 + strategy_id None 으로.
    k660 = make_position_key("000660", "S04_swing_breakout")
    rec = data["positions"][k660]
    rec["position"]["strategy_id"] = None
    del data["positions"][k660]
    data["positions"]["000660"] = rec  # 구 symbol 키 + None strategy
    path.write_text(json.dumps(data), encoding="utf-8")
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert make_position_key("005930", "S04_swing_breakout") in book2.positions  # 정상 복원
    assert book2.has_symbol("000660") is False  # strategy None → evict(좀비 차단)
