"""DK-18 S2-①: band 전이 관측 원장 — 레코드 계약·사유 보존·무전이 0-write·sink 미주입 불변.

2026-09-03 프리마켓 실사고 환류: 시나리오 153건 중 104건이 개장 85분 전 첫 ``advance_band``
1패스에서 ABORT 되고 24h 쿨다운이 찍혔는데, 그 사실이 로그·원장 어디에도 없어
``scenario_enqueue_cooldown_skip`` 이라는 간접 증상으로만 보였다. 이 테스트가 잠그는 계약 =
**전이마다 사유·마크·좌표·쿨다운이 1차 증거로 남는다**(다음 슬라이스의 수리 효과를 이 원장으로 검증).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta
from pathlib import Path

from stockbot.scenario.scenario_queue import (
    BAND_TRANSITION_SCHEMA_VERSION,
    Archetype,
    BandTransitionRecord,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.quant.setup_geometry import plan_coordinate_fingerprint

_NOW = datetime(2026, 9, 3, 4, 0, 0, tzinfo=UTC)

# BandTransitionRecord.to_dict() 의 키 전수(계약). 필드가 늘거나 줄면 이 테스트가 먼저 깨진다 —
# 원장 소비자(분석·리플레이 대조)가 읽는 스키마는 조용히 바뀌면 안 된다.
_EXPECTED_KEYS = {
    "schema_version",
    "at_utc",
    "trading_date",
    "scenario_id",
    "symbol",
    "playbook",
    "style",
    "archetype",
    "from_state",
    "to_state",
    "reason",
    "mark",
    "band_best",
    "band_worst",
    "entry1",
    "entry1_best",
    "entry2",
    "stop",
    "target",
    "zone_lo",
    "zone_hi",
    "invalidation_tokens",
    "invalidation_fired",
    "cooldown_until",
    "scan_strategy",
    "entry_strategy",
    "origin",
    "coord_source",
    # W2-6(2026-09-06) 좌표 지문 축 — 적재 시점 계획 좌표 vs 이 전이가 본 좌표, 그리고 판정.
    "plan_fingerprint",
    "coord_fingerprint",
    "coord_drifted",
}


def _view() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(support=90.0), activation_required=(), risk_flags=(),
        engine_votes=(), scenario_entry=100.0, scenario_stop=90.0,
    )


def _rec(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "SWING_PULLBACK_BUY",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry1_best": 95.0,
        "stop": 90.0,
        "target": 120.0,
        "zone_lo": 94.0,
        "zone_hi": 101.0,
        "candidate_view": _view(),
        "invalidation": ("support_break_intraday",),
        "style": "SWING",
        "scan_strategy": "RVOL_SPIKE",
        "entry_strategy": "PULLBACK",
        "trading_date": "2026-09-03",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _collect(store: ScenarioQueueStore, mark: float, **kw) -> list[BandTransitionRecord]:
    """advance_band 1패스를 돌리고 sink 가 받은 레코드를 그대로 돌려준다."""
    seen: list[BandTransitionRecord] = []
    store.advance_band(
        lambda _s: mark,
        now=kw.pop("now", _NOW),
        use_scenario_invalidation=True,
        use_entry_gate_profile=True,
        transition_sink=seen.extend,
        **kw,
    )
    return seen


# ── 레코드 계약 ────────────────────────────────────────────────────────────────
def test_record_contract_carries_reason_mark_coords_and_cooldown(tmp_path: Path):
    """ABORT 1건이 사유·마크·좌표·상태전후·식별자·쿨다운을 전부 실어야 한다(필드 전수)."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(), now=_NOW)

    rows = _collect(store, 89.6)  # 89.6 <= stop(90) · support 임계(89.55) 위 = price_stop 단독
    assert len(rows) == 1
    row = rows[0]
    d = row.to_dict()

    assert set(d) == _EXPECTED_KEYS
    assert d["schema_version"] == BAND_TRANSITION_SCHEMA_VERSION
    assert (d["from_state"], d["to_state"]) == ("WATCH", "ABORTED")
    assert d["reason"] == "price_stop"
    assert d["mark"] == 89.6
    assert (d["entry1"], d["entry1_best"], d["stop"]) == (100.0, 95.0, 90.0)
    assert (d["band_best"], d["band_worst"]) == (95.0, 100.0)
    assert (d["target"], d["zone_lo"], d["zone_hi"]) == (120.0, 94.0, 101.0)
    assert d["symbol"] == "005930" and d["playbook"] == "SWING_PULLBACK_BUY"
    assert d["style"] == "SWING" and d["archetype"] == Archetype.PULLBACK.value
    # W2-6: 이 전이가 본 좌표의 지문은 항상 실린다. 계획 지문이 없는(구) 레코드는 갈림 판정이
    # 불가하므로 ``None`` — "안 갈렸다(False)"로 낙하시키면 원장이 거짓 정상을 보고한다.
    assert d["coord_fingerprint"] == plan_coordinate_fingerprint(
        setup=d["playbook"], entry1=d["entry1"], entry2=d["entry2"],
        stop=d["stop"], target=d["target"], invalidation=d["invalidation_tokens"],
    )
    assert (d["plan_fingerprint"], d["coord_drifted"]) == ("", None)
    assert d["trading_date"] == "2026-09-03"
    assert d["scenario_id"] and d["at_utc"] == _NOW.isoformat()
    assert d["scan_strategy"] == "RVOL_SPIKE" and d["entry_strategy"] == "PULLBACK"
    assert (d["origin"], d["coord_source"]) == ("scan", "scan")
    # DAY 쿨다운 6h 가 이 전이에서 각인됐다는 사실 자체가 원장에 남는다(재적재 차단의 1차 증거).
    # STR-3: DAY 6h 쿨다운 행 삭제 → SWING 24h 단일.
    assert d["cooldown_until"] == (_NOW + timedelta(hours=24)).isoformat()
    # 평가는 됐고 발화 토큰은 없다 — None(미확인)과 구분된다.
    assert d["invalidation_tokens"] == ["support_break_intraday"]
    assert d["invalidation_fired"] == []
    assert json.loads(json.dumps(d, allow_nan=False)) == d  # JSONL 직렬화 가능


def test_abort_reason_invalidation_keeps_fired_token(tmp_path: Path):
    """2026-09-03 실사고 형상: 눌림 밴드 진입가가 trigger_ref(entry1) 아래라 ENTER_BAND 대신 ABORT.

    사유 문자열 'invalidation' 과 **어느 토큰이 발화했는지**가 그대로 남아야 원인 지목이 가능하다.
    """
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(invalidation=("trigger_level_break_intraday",)), now=_NOW)

    rows = _collect(store, 96.0)  # 밴드 안(95~100)이지만 entry1·(1-0.5%)=99.5 미만 → trigger_break
    assert len(rows) == 1
    assert rows[0].to_state == "ABORTED"
    assert rows[0].reason == "invalidation"
    assert rows[0].invalidation_fired == ("trigger_level_break_intraday",)
    assert rows[0].mark == 96.0
    assert store.active_records() == []


def test_abort_reason_price_stop_is_verbatim(tmp_path: Path):
    """mark <= stop 은 'price_stop' 으로만 남는다(무효화 토큰과 뭉뚱그리지 않는다)."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(invalidation=()), now=_NOW)

    rows = _collect(store, 88.0)
    assert [(r.reason, r.to_state) for r in rows] == [("price_stop", "ABORTED")]
    assert rows[0].invalidation_fired == ()


def test_triggered_state_abort_is_also_recorded(tmp_path: Path):
    """EB-6 TRIGGERED abort-only 인라인 경로(별도 분기)도 관측에서 빠지지 않는다."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    rec = store.enqueue(_rec(invalidation=()), now=_NOW)
    store.mark_triggered(rec.scenario_id, at=_NOW.isoformat())

    rows = _collect(store, 85.0, now=_NOW + timedelta(minutes=1))
    assert len(rows) == 1
    assert (rows[0].from_state, rows[0].to_state) == ("TRIGGERED", "ABORTED")
    assert rows[0].reason == "price_stop"
    # STR-3: DAY 6h 쿨다운 행 삭제 → SWING 24h 단일.
    assert rows[0].cooldown_until == (_NOW + timedelta(minutes=1, hours=24)).isoformat()


def test_non_terminal_transitions_recorded_without_cooldown(tmp_path: Path):
    """→IN_BAND · →TRIGGERED(FORCE) 도 같은 레코드로 남고, 쿨다운은 각인되지 않는다."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(invalidation=()), now=_NOW)

    enter = _collect(store, 97.0)
    assert [(r.from_state, r.to_state, r.reason) for r in enter] == [
        ("WATCH", "IN_BAND", "enter_band")
    ]
    assert enter[0].cooldown_until is None

    force = _collect(store, 100.0, now=_NOW + timedelta(seconds=1))
    assert [(r.from_state, r.to_state, r.reason) for r in force] == [
        ("IN_BAND", "TRIGGERED", "force_at_edge")
    ]
    assert force[0].cooldown_until is None and force[0].mark == 100.0


def test_sink_absent_leaves_behaviour_unchanged(tmp_path: Path):
    """sink 미주입 = 기존 거동(전이·상태·쿨다운 동일)."""
    store_a = ScenarioQueueStore(tmp_path / "a.json", lock_path=tmp_path / "a.lock")
    store_b = ScenarioQueueStore(tmp_path / "b.json", lock_path=tmp_path / "b.lock")
    store_a.enqueue(_rec(), now=_NOW)
    store_b.enqueue(_rec(), now=_NOW)

    plain = store_a.advance_band(
        lambda _s: 89.6, now=_NOW,
        use_scenario_invalidation=True, use_entry_gate_profile=True,
    )
    observed = store_b.advance_band(
        lambda _s: 89.6, now=_NOW,
        use_scenario_invalidation=True, use_entry_gate_profile=True,
        transition_sink=lambda _rows: None,
    )
    assert [(t.symbol, t.from_state, t.to_state, t.reason, t.at) for t in plain] == [
        (t.symbol, t.from_state, t.to_state, t.reason, t.at) for t in observed
    ]
    assert store_a.active_records() == store_b.active_records() == []
    assert store_a.cooldowns(now=_NOW) == store_b.cooldowns(now=_NOW) != {}


def test_sink_failure_does_not_break_the_pass(tmp_path: Path):
    """관측 실패가 큐 전진·전이 반환을 절대 막지 않는다(fail-soft)."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(), now=_NOW)

    def _boom(_rows):
        raise OSError("disk full")

    trans = store.advance_band(
        lambda _s: 89.6, now=_NOW,
        use_scenario_invalidation=True, use_entry_gate_profile=True,
        transition_sink=_boom,
    )
    assert [t.to_state for t in trans] == [ScenarioState.ABORTED]
    assert store.active_records() == []  # 상태 전진은 그대로 커밋됐다


