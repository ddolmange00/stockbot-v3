"""STR-13 — 장중 감시 슬롯의 "신규 후보 추가 금지" 계약(`STRATEGY.md` §12).

검증 축: ``_enqueue_written_scenarios(update_only=True)`` 는 **이미 활성인 (symbol, playbook)
키만** 갱신하고 새 키를 큐에 넣지 않는다. 후보 파일·거절 원장 산출은 이 플래그와 무관하다
(이 테스트는 큐 경계만 본다 — 스캔 자체는 네트워크가 필요하다).
"""
from __future__ import annotations

from datetime import UTC, datetime

from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)

_NOW_ISO = "2026-05-29T04:00:00+00:00"
_EXPIRES = "2999-01-01T00:00:00+00:00"
_NOW = datetime(2026, 5, 29, 4, 0, tzinfo=UTC)


def _candidate(symbol: str) -> CandidateItem:
    """시나리오 좌표를 가진 큐-적재 가능 후보(test_scenario_queue_cutover 픽스처와 같은 형상)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _enqueue(store, items, *, update_only: bool) -> None:
    _enqueue_written_scenarios(
        store, items, DataQuality(status="OK", provider="test"),
        scan_profile="INTRADAY_HOT", trading_date="2026-05-29", now_iso=_NOW_ISO,
        market="KR", scan_mode="INTRADAY", file_expires_at=_EXPIRES,
        update_only=update_only,
    )


def test_premarket_enqueues_new_keys(tmp_path) -> None:
    store = ScenarioQueueStore(tmp_path / "queue.json")
    _enqueue(store, [_candidate("000660")], update_only=False)
    assert [key[0] for key in store.state_map()] == ["000660"]


def test_update_only_refuses_to_add_a_new_key(tmp_path) -> None:
    store = ScenarioQueueStore(tmp_path / "queue.json")
    _enqueue(store, [_candidate("000660")], update_only=True)
    assert dict(store.state_map()) == {}


def test_update_only_still_refreshes_an_active_key(tmp_path) -> None:
    """07:00 이 적재한 시나리오는 장중 슬롯이 계속 갱신한다(감시·rescue 는 살아 있다)."""
    store = ScenarioQueueStore(tmp_path / "queue.json")
    _enqueue(store, [_candidate("000660")], update_only=False)
    before = dict(store.state_map())

    _enqueue(store, [_candidate("000660"), _candidate("005930")], update_only=True)
    after = dict(store.state_map())
    assert list(after) == list(before)              # 새 종목(005930)은 들어오지 않았다
    assert [key[0] for key in after] == ["000660"]
