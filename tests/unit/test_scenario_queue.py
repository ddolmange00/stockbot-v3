"""Tests for scenario_queue — 진입 前 시나리오 상태의 crash-only 영속 프리미티브 (S4-4).

오프라인 완결(소비자 없이 전 분기 커버). tmp_path 로 전역 파일 미접촉. 커버 축:
상태기계 합법/불법 전이 · 진입後 abort 금지 · TTL · 쿨다운 · fire-after-save 멱등 ·
crash 재로드 파티션 · corrupt 격리(레코드/파일) · C7/C8 데이터 게이트 · 중복 idempotent ·
R4 불변식(zone 도달 전 발주 = 예외).
"""
from __future__ import annotations

from dataclasses import dataclass, replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.entry.retest import SEM_BAR_INTEGRITY_DEGRADED, SEM_INTRADAY_APPROX
from stockbot.markets.kr.calendar.kr_calendar import KR_MARKET, add_trading_days
from stockbot.scenario.scenario_queue import (
    LEG1,
    LEG2,
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioRecordError,
    ScenarioState,
    ScenarioStateError,
    ScenarioStoreError,
    ScenarioStoreUnavailableError,
    _retest_advance,
    _retest_hold_verdict,
    is_legal_transition,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence

_NOW = datetime(2026, 6, 15, 0, 0, 0, tzinfo=UTC)


def _view(symbol: str = "005930") -> CandidateItem:
    """F1: 시나리오가 임베드하는 candidate_view 스냅샷(스키마-유효 — 큐 직렬화 round-trip 검증 통과)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _evidence_view(symbol: str, *, candidate_id: str, pit_cutoff: str) -> CandidateItem:
    evidence = CandidateEvidence(
        candidate_id=candidate_id,
        scan_run_id=candidate_id.split(":", 1)[0],
        symbol=symbol,
        market="KR",
        selection_rank=1,
        display_rank=1,
        origin="UNIVERSE_SCAN",
        pit_cutoff=pit_cutoff,
        feature_revision="git:test",
        bar_revision=f"krx:{symbol}:2026-06-14",
    )
    return replace(_view(symbol), candidate_evidence=evidence)


# ── fixtures / builders ─────────────────────────────────────────────────────────
def _store(tmp_path, **kw) -> ScenarioQueueStore:
    return ScenarioQueueStore(
        tmp_path / "scenario_queue.json",
        cooldown_hours=24.0,
        approach_pct=0.01,
        **kw,
    )


def _expiry(
    store: ScenarioQueueStore, style: str = "SWING", created: datetime | None = None,
) -> datetime:
    """이 store 의 TTL 만료 시각(STR-16 거래일 축). 테스트는 달력시간 상수를 박지 않는다 —
    TTL 은 거래일이라 적재 요일·연휴에 따라 달력 간격이 달라진다."""
    return datetime.fromisoformat(
        store._compute_expires(created if created is not None else _NOW, style)
    )


def _pullback_record(**over) -> ScenarioRecord:
    """롱-온리 눌림 시나리오: entry 아래로 내려와 터치. stop < entry2 < entry1 < target."""
    base = {
        "symbol": "005930",
        "playbook": "value_pullback_buy",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry2": 95.0,
        "stop": 90.0,
        "candidate_view": _view("005930"),
        "target": 120.0,
        "zone_lo": 99.0,
        "zone_hi": 105.0,
        "style": "SWING",
        "scan_strategy": "SCREENER_SWING_QUALITY",
        "entry_strategy": "SUPPORT_WAIT",
        "scan_profile": "PREMARKET_DAILY",
        "trading_date": "2026-06-15",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _breakout_record(**over) -> ScenarioRecord:
    """돌파 시나리오: entry 위로 올라와 도달. stop < entry1 < target."""
    base = {
        "symbol": "000660",
        "playbook": "momentum_breakout",
        "archetype": Archetype.BREAKOUT,
        "entry1": 200.0,
        "stop": 180.0,
        "candidate_view": _view("000660"),
        "target": 260.0,
        "zone_lo": 190.0,
        "zone_hi": 205.0,
        "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _mark(price):
    return lambda _symbol: price


# ── ① 스키마 생성 불변식(C3) ─────────────────────────────────────────────────────
def test_record_valid_construction():
    rec = _pullback_record()
    assert rec.state is ScenarioState.WATCH
    assert rec.fired_legs == ()


@pytest.mark.parametrize("over", [
    {"symbol": ""},
    {"playbook": " "},
    {"entry1": 0.0},
    {"entry1": float("nan")},
    {"stop": 100.0},            # stop == entry1 (must be below)
    {"stop": 110.0},            # stop above entry1
    {"entry2": 100.0},          # entry2 == entry1 (must be strictly below)
    {"entry2": 89.0},           # entry2 below stop
    {"target": -1.0},
    {"zone_lo": 105.0, "zone_hi": 99.0},  # lo > hi
    {"style": "SCALP"},         # not in STYLES
])
def test_record_invalid_construction_fails_loud(over):
    with pytest.raises(ScenarioRecordError):
        _pullback_record(**over)


def test_record_zone_half_set_rejected():
    with pytest.raises(ScenarioRecordError):
        _pullback_record(zone_lo=99.0, zone_hi=None)


def test_record_roundtrip_to_from_dict():
    rec = _pullback_record(scenario_id="abc123", created_at=_NOW.isoformat(),
                           expires_at=(_NOW + timedelta(hours=24)).isoformat())
    d = rec.to_dict()
    back = ScenarioRecord.from_dict(d)
    assert back == rec


def test_record_roundtrip_preserves_candidate_evidence_identity():
    evidence = CandidateEvidence(
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        symbol="005930",
        market="KR",
        selection_rank=4,
        display_rank=2,
        origin="UNIVERSE_SCAN",
        pit_cutoff="2026-06-15T00:00:00+00:00",
        feature_revision="git:test",
        bar_revision="fake:005930:2026-06-14",
    )
    rec = _pullback_record(candidate_view=replace(_view(), candidate_evidence=evidence))

    back = ScenarioRecord.from_dict(rec.to_dict())

    assert back.candidate_view.candidate_evidence == evidence


def test_record_roundtrip_preserves_scenario_match_identity():
    rec = _pullback_record(
        scenario_id="scenario-1",
        scenario_revision="scenario.rev1",
        match_set_id="match-set-1",
    )

    back = ScenarioRecord.from_dict(rec.to_dict())

    assert back.scenario_revision == "scenario.rev1"
    assert back.match_set_id == "match-set-1"


def test_record_from_dict_corrupt_raises():
    with pytest.raises(ScenarioRecordError):
        ScenarioRecord.from_dict({"symbol": "X", "playbook": "p"})  # missing entry1/stop


# ── 전이표 합법/불법(원칙 H) ────────────────────────────────────────────────────
def test_legal_transition_table():
    S = ScenarioState
    assert is_legal_transition(S.WATCH, S.APPROACH)
    assert is_legal_transition(S.WATCH, S.TRIGGERED)             # D1: would_trigger 권위(mark_triggered)
    assert is_legal_transition(S.APPROACH, S.TRIGGERED)
    assert is_legal_transition(S.TRIGGERED, S.SUBMITTED_LEG1)
    assert is_legal_transition(S.TRIGGERED, S.APPROACH)          # re-arm(수동/미래·advance 는 미생성)
    assert is_legal_transition(S.ENTERED_LEG1, S.ENTERED_LEG2)
    assert is_legal_transition(S.ENTERED_LEG1, S.MANAGED)
    assert is_legal_transition(S.ENTERED_LEG2, S.MANAGED)
    # pre-position abort/expire
    for pre in (S.WATCH, S.APPROACH, S.TRIGGERED):
        assert is_legal_transition(pre, S.ABORTED)
        assert is_legal_transition(pre, S.EXPIRED)


def test_illegal_transitions():
    S = ScenarioState
    # skip forward
    assert not is_legal_transition(S.WATCH, S.ENTERED_LEG1)
    assert not is_legal_transition(S.APPROACH, S.ENTERED_LEG1)
    # in-position: EXPIRED 금지. ABORTED 는 void_orphan_entry(포지션 없는 fire residual) 전용으로 합법.
    assert is_legal_transition(S.ENTERED_LEG1, S.ABORTED)
    assert is_legal_transition(S.ENTERED_LEG2, S.ABORTED)
    assert not is_legal_transition(S.ENTERED_LEG1, S.EXPIRED)
    assert not is_legal_transition(S.ENTERED_LEG2, S.EXPIRED)
    # terminal is a sink
    for term in (S.MANAGED, S.ABORTED, S.EXPIRED):
        for nxt in S:
            assert not is_legal_transition(term, nxt)


def test_with_state_illegal_raises():
    rec = _pullback_record()
    with pytest.raises(ScenarioStateError):
        rec.with_state(ScenarioState.ENTERED_LEG1, at=_NOW.isoformat())


# ── ④ enqueue 게이트 ────────────────────────────────────────────────────────────
def test_enqueue_new_assigns_lifecycle(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    assert enq is not None
    assert enq.scenario_id  # id assigned
    assert enq.created_at == _NOW.isoformat()
    assert enq.state is ScenarioState.WATCH
    # C6 expires: 적재일 + 5 **거래일**, 시각은 적재 시각 그대로(STR-16 · 캘린더 독립 산출로 대조).
    assert enq.expires_at.startswith(add_trading_days(KR_MARKET, "2026-06-15", 5))
    assert datetime.fromisoformat(enq.expires_at).timetz() == _NOW.timetz()
    assert store.active_records()[0].scenario_id == enq.scenario_id


def test_enqueue_unknown_style_falls_back_to_default_ttl(tmp_path):
    """style 미상(구 레코드·필드 부재) → 표 miss → default TTL(1 거래일). 무한 생존 금지."""
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(style=None), data_quality="OK", now=_NOW)
    assert enq.expires_at.startswith(add_trading_days(KR_MARKET, "2026-06-15", 1))


@pytest.mark.parametrize("status", ["CORRUPT", "STALE"])
def test_enqueue_data_quality_reject(tmp_path, status):
    store = _store(tmp_path)
    assert store.enqueue(_pullback_record(), data_quality=status, now=_NOW) is None
    assert store.active_records() == []


def test_enqueue_data_quality_ok_and_warn_accepted(tmp_path):
    store = _store(tmp_path)
    assert store.enqueue(_pullback_record(), data_quality="OK", now=_NOW) is not None
    assert store.enqueue(_breakout_record(), data_quality="WARN", now=_NOW) is not None


def test_enqueue_data_quality_object(tmp_path):
    class _DQ:
        status = "STALE"

    store = _store(tmp_path)
    assert store.enqueue(_pullback_record(), data_quality=_DQ(), now=_NOW) is None


def test_enqueue_duplicate_idempotent_refresh(tmp_path):
    store = _store(tmp_path)
    first = store.enqueue(_pullback_record(entry1=100.0), data_quality="OK", now=_NOW)
    # same symbol x playbook, updated coordinates
    second = store.enqueue(
        _pullback_record(entry1=101.0, entry2=96.0), data_quality="OK",
        now=_NOW + timedelta(minutes=5),
    )
    assert second is not None
    assert second.scenario_id == first.scenario_id      # identity preserved
    assert second.created_at == first.created_at         # lifecycle preserved
    assert second.entry1 == 101.0                        # coords refreshed
    assert len(store.active_records()) == 1              # no duplicate


def test_enqueue_duplicate_with_position_preserves(tmp_path):
    """포지션 有(fired_legs) 활성 중복 → 좌표 갱신 금지·기존 보존."""
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    # drive to ENTERED_LEG1 — D1: trigger via would_trigger authority (mark_triggered), then fire
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    # re-enqueue with different coords must NOT mutate the live position
    dup = store.enqueue(_breakout_record(entry1=210.0), data_quality="OK",
                        now=_NOW + timedelta(minutes=4))
    assert dup.state is ScenarioState.SUBMITTED_LEG1
    assert dup.entry1 == 200.0                            # unchanged
    assert dup.fired_legs == (LEG1,)


def test_enqueue_newer_evidence_starts_fresh_lifecycle_without_old_stop_or_state(tmp_path):
    store = _store(tmp_path)
    old = store.enqueue(
        _breakout_record(
            candidate_view=_evidence_view(
                "000660", candidate_id="scan-old:000660", pit_cutoff=_NOW.isoformat()
            ),
            scenario_id="scenario-old",
            expires_at=(_NOW + timedelta(hours=24)).isoformat(),
        ),
        data_quality="OK",
        now=_NOW,
    )
    store.mark_triggered(old.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    store.rewrite_preentry(
        old.scenario_id, stop=190.0, target=270.0,
        now=_NOW + timedelta(minutes=2), reason="raise_old_stop",
    )

    newer_at = _NOW + timedelta(hours=1)
    fresh = store.enqueue(
        _breakout_record(
            entry1=210.0,
            stop=175.0,
            target=280.0,
            candidate_view=_evidence_view(
                "000660", candidate_id="scan-new:000660", pit_cutoff=newer_at.isoformat()
            ),
            scenario_id="scenario-new",
            expires_at=(newer_at + timedelta(hours=24)).isoformat(),
        ),
        data_quality="OK",
        now=newer_at,
    )

    assert fresh.scenario_id == "scenario-new"
    assert fresh.created_at == newer_at.isoformat()
    assert fresh.expires_at == (newer_at + timedelta(hours=24)).isoformat()
    assert fresh.state is ScenarioState.WATCH
    assert fresh.stop == 175.0
    assert fresh.abort_reason is None
    assert len(store.active_records()) == 1


def test_enqueue_older_evidence_cannot_overwrite_newer_candidate_view(tmp_path):
    store = _store(tmp_path)
    newer_at = _NOW + timedelta(hours=2)
    current = store.enqueue(
        _breakout_record(
            entry1=220.0,
            candidate_view=_evidence_view(
                "000660", candidate_id="scan-new:000660", pit_cutoff=newer_at.isoformat()
            ),
            scenario_id="scenario-new",
            expires_at=(newer_at + timedelta(hours=24)).isoformat(),
        ),
        data_quality="OK",
        now=newer_at,
    )

    replay = store.enqueue(
        _breakout_record(
            entry1=200.0,
            candidate_view=_evidence_view(
                "000660", candidate_id="scan-old:000660", pit_cutoff=_NOW.isoformat()
            ),
            scenario_id="scenario-old",
            expires_at=(_NOW + timedelta(hours=24)).isoformat(),
        ),
        data_quality="OK",
        now=newer_at + timedelta(minutes=5),
    )

    assert replay == current
    persisted = store.active_records()[0]
    assert persisted.scenario_id == "scenario-new"
    assert persisted.entry1 == 220.0
    assert persisted.candidate_view.candidate_evidence.candidate_id == "scan-new:000660"


def test_enqueue_new_evidence_never_mutates_submitted_record(tmp_path):
    store = _store(tmp_path)
    old = store.enqueue(
        _breakout_record(
            candidate_view=_evidence_view(
                "000660", candidate_id="scan-old:000660", pit_cutoff=_NOW.isoformat()
            ),
            scenario_id="scenario-old",
        ),
        data_quality="OK",
        now=_NOW,
    )
    store.mark_triggered(old.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    submitted, _ = store.record_fire(
        old.scenario_id, LEG1, now=_NOW + timedelta(minutes=2)
    )
    newer_at = _NOW + timedelta(hours=1)

    result = store.enqueue(
        _breakout_record(
            entry1=230.0,
            candidate_view=_evidence_view(
                "000660", candidate_id="scan-new:000660", pit_cutoff=newer_at.isoformat()
            ),
            scenario_id="scenario-new",
        ),
        data_quality="OK",
        now=newer_at,
    )

    assert result == submitted
    assert store.active_records()[0] == submitted


# ── ② advance_all = 관측 라벨링 + TTL 만(D1/D2: 트리거 판정·auto-abort 없음) ─────────
def test_advance_labels_approach_only(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    # far above zone → no transition
    t0 = store.advance_all(_mark(130.0), now=_NOW + timedelta(minutes=1))
    assert t0 == []
    assert store.active_records()[0].state is ScenarioState.WATCH
    # into approach band [99,105] → APPROACH label (관측 전용)
    t1 = store.advance_all(_mark(103.0), now=_NOW + timedelta(minutes=2))
    assert [t.to_state for t in t1] == [ScenarioState.APPROACH]
    # D1: reaching entry price does NOT trigger via advance (would_trigger authority owns triggering) —
    # advance keeps it APPROACH; only mark_triggered promotes to TRIGGERED.
    t2 = store.advance_all(_mark(99.5), now=_NOW + timedelta(minutes=3))
    assert t2 == []
    assert store.active_records()[0].state is ScenarioState.APPROACH
    assert enq.scenario_id


def test_advance_does_not_auto_abort_on_stop_breach(tmp_path):
    # D2: invalidation ownership = invalidation veto (counterfactual measurement 보존). advance never
    # aborts on a stop breach — the record stays WATCH (mark far from zone, below stop).
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    t = store.advance_all(_mark(89.0), now=_NOW + timedelta(minutes=1))   # <= stop(90)
    assert t == []
    survivors = store.active_records()
    assert len(survivors) == 1
    assert survivors[0].state is ScenarioState.WATCH
    assert store.cooldowns(now=_NOW + timedelta(minutes=1)) == {}         # no abort → no cooldown


# ── D1: mark_triggered = would_trigger 권위 구동 트리거 ───────────────────────────
def test_mark_triggered_from_watch_direct(tmp_path):
    # D1: authority can promote WATCH → TRIGGERED directly (no forced APPROACH staging).
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    rec = store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    assert rec.state is ScenarioState.TRIGGERED
    assert store.active_records()[0].state is ScenarioState.TRIGGERED


def test_mark_triggered_from_approach(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.advance_all(_mark(195.0), now=_NOW + timedelta(minutes=1))   # WATCH→APPROACH (label)
    rec = store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    assert rec.state is ScenarioState.TRIGGERED


def test_mark_triggered_idempotent(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    first = store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    again = store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=5)).isoformat())
    assert again.state is ScenarioState.TRIGGERED
    assert again.last_transition_at == first.last_transition_at        # idempotent no-op (no re-write)


def test_mark_triggered_illegal_from_entered_raises(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=2))   # → ENTERED_LEG1
    with pytest.raises(ScenarioStateError):
        store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=3)).isoformat())


def test_mark_triggered_unknown_id_raises(tmp_path):
    store = _store(tmp_path)
    with pytest.raises(KeyError):
        store.mark_triggered("nope", at=_NOW.isoformat())


# ── ② TTL expire (진입前만) ─────────────────────────────────────────────────────
def test_advance_ttl_expires_and_cooldown(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    later = _expiry(store) + timedelta(minutes=1)   # past TTL(5 거래일)
    t = store.advance_all(_mark(130.0), now=later)   # far from zone; only TTL fires
    assert [x.to_state for x in t] == [ScenarioState.EXPIRED]
    assert [x.reason for x in t] == ["ttl_expired"]
    assert store.active_records() == []
    assert "005930|value_pullback_buy" in store.cooldowns(now=later)


def test_late_restart_does_not_restart_expired_cooldown_window(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)

    # 만료 훨씬 뒤에 재기동: 쿨다운 앵커 = 실제 만료 시각이라 창(만료+24h)은 이미 지났다.
    late = _expiry(store) + timedelta(hours=25)
    store.advance_all(_mark(130.0), now=late)

    assert store.active_records() == []
    assert store.cooldowns(now=late) == {}


def test_advance_ttl_expires_triggered_without_fired_legs(tmp_path):
    """TRIGGERED 좀비 만료(2026-07-21 011070 실사고): 트리거 마커만 있고 발주·체결(fired_legs)이
    없는 레코드는 TTL 을 넘기면 EXPIRED — 구 거동은 TRIGGERED 무조건 면제라 큐에 불멸 생존했다."""
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    assert store.active_records()[0].state is ScenarioState.TRIGGERED
    assert not store.active_records()[0].fired_legs
    t = store.advance_all(_mark(130.0), now=_expiry(store) + timedelta(minutes=1))
    assert [x.to_state for x in t] == [ScenarioState.EXPIRED]
    assert [x.reason for x in t] == ["ttl_expired"]
    assert store.active_records() == []


def test_advance_no_mark_only_ttl(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    # mark None → no state advance, not yet expired
    t = store.advance_all(lambda _s: None, now=_NOW + timedelta(minutes=1))
    assert t == []
    assert store.active_records()[0].state is ScenarioState.WATCH


# ── ② 진입後 abort-evict 금지(무보호 고아 차단) ─────────────────────────────────
def test_entered_position_not_evicted_by_stop_or_ttl(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    # stop breach AND way past TTL — must NOT abort/expire (position exists)
    t = store.advance_all(_mark(150.0), now=_NOW + timedelta(hours=48))
    assert t == []
    survivors = store.active_records()
    assert len(survivors) == 1
    assert survivors[0].state is ScenarioState.SUBMITTED_LEG1


# ── ③ fire-after-save 멱등 + R4 ────────────────────────────────────────────────
def test_record_fire_leg1_commits_before_return(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    fired, newly = store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    assert newly is True                                  # first fire → runner submits
    assert fired.state is ScenarioState.SUBMITTED_LEG1
    assert fired.fired_legs == (LEG1,)
    # persisted (a fresh store on same path sees it = committed before return)
    reloaded = ScenarioQueueStore(tmp_path / "scenario_queue.json").active_records()
    assert reloaded[0].fired_legs == (LEG1,)


def test_record_fire_idempotent_noop(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    first, first_newly = store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    again, again_newly = store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=9))
    # F2: newly_fired distinguishes the first fire (runner submits) from an idempotent re-call
    # (runner MUST skip the order) — the consumer keys the submit-skip on this flag structurally.
    assert first_newly is True
    assert again_newly is False
    assert again.state is ScenarioState.SUBMITTED_LEG1
    assert again.fired_legs == (LEG1,)
    assert again.last_transition_at == first.last_transition_at   # no re-write


def test_record_fire_r4_before_trigger_raises(tmp_path):
    """R4: zone 도달(TRIGGERED) 전 fire 시도 = 예외."""
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    # still WATCH
    with pytest.raises(ScenarioStateError):
        store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=1))
    # advance to APPROACH — still pre-trigger
    store.advance_all(_mark(195.0), now=_NOW + timedelta(minutes=1))
    with pytest.raises(ScenarioStateError):
        store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=2))


def test_record_fire_leg2_requires_leg1(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())  # TRIGGERED
    # leg2 before leg1 → illegal
    with pytest.raises(ScenarioStateError):
        store.record_fire(enq.scenario_id, LEG2, now=_NOW + timedelta(minutes=3))
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    leg2, leg2_newly = store.record_fire(enq.scenario_id, LEG2, now=_NOW + timedelta(minutes=4))
    assert leg2_newly is True
    assert leg2.state is ScenarioState.SUBMITTED_LEG2
    assert leg2.fired_legs == (LEG1, LEG2)


def test_record_fire_bad_leg_name(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    with pytest.raises(ValueError):
        store.record_fire(enq.scenario_id, "leg3", now=_NOW)


def test_record_fire_unknown_id(tmp_path):
    store = _store(tmp_path)
    with pytest.raises(KeyError):
        store.record_fire("nope", LEG1, now=_NOW)


# ── handoff_to_manage ───────────────────────────────────────────────────────────
def test_handoff_to_manage_evicts(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    tr = store.handoff_to_manage(enq.scenario_id, now=_NOW + timedelta(minutes=4))
    assert tr.to_state is ScenarioState.MANAGED
    assert store.active_records() == []                    # evicted (terminal)
    # MANAGED is success → no cooldown
    assert store.cooldowns(now=_NOW + timedelta(minutes=4)) == {}


def test_handoff_requires_position(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    with pytest.raises(ScenarioStateError):
        store.handoff_to_manage(enq.scenario_id, now=_NOW)


# ── 쿨다운 재적재 차단 + 창 만료 후 허용 ─────────────────────────────────────────
def test_cooldown_blocks_reenqueue(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    # D2: cooldown source is TTL expiry (advance no longer auto-aborts). Expire past the TTL.
    expiry = _expiry(store)
    store.advance_all(_mark(130.0), now=expiry + timedelta(minutes=1))   # EXPIRED → cooldown
    # re-enqueue same symbol x playbook within cooldown window → blocked (SWING 창 24h).
    blocked = store.enqueue(_pullback_record(), data_quality="OK", now=expiry + timedelta(hours=6))
    assert blocked is None
    assert store.active_records() == []


def test_cooldown_expires_allows_reenqueue(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    expiry = _expiry(store)
    store.advance_all(_mark(130.0), now=expiry + timedelta(minutes=1))  # EXPIRED → SWING 쿨다운(24h)
    # 창 = 실제 만료 + 24h → 그 뒤(만료+25h)면 재적재 허용.
    allowed = store.enqueue(_pullback_record(), data_quality="OK", now=expiry + timedelta(hours=25))
    assert allowed is not None
    assert len(store.active_records()) == 1


# ── B-3: style-aware 쿨다운 (SWING 24h — prior·shadow 보정) ─────────────────────────
def test_cooldown_window_injected_map_is_honoured(tmp_path):
    # 주입 style map 이 코드 기본(SWING 24h)을 덮는다 — 짧은 창(6h)이면 재무장이 빨라진다.
    # STR-3(2026-09-15): 코드 기본 DAY 6h 행은 단타 폐기와 함께 삭제됐다(주입은 여전히 유효).
    store = _store(tmp_path, cooldown_hours_by_style={"SWING": 6.0})
    store.enqueue(_pullback_record(style="SWING"), data_quality="OK", now=_NOW)
    later = _expiry(store) + timedelta(minutes=1)  # TTL 경과 → EXPIRED + 쿨다운(expiry 기준)
    store.advance_all(_mark(130.0), now=later)
    assert store.active_records() == []
    # 실제 expiry 기준 창 안(later+4h) 차단 · 밖(later+7h) 허용.
    assert store.enqueue(_pullback_record(style="SWING"), data_quality="OK",
                         now=later + timedelta(hours=4)) is None
    assert store.enqueue(_pullback_record(style="SWING"), data_quality="OK",
                         now=later + timedelta(hours=7)) is not None


def test_cooldown_window_swing_longer(tmp_path):
    # SWING 돌파는 긴 창(24h) — 6h 창이었다면 풀렸을 +7h 에도 여전히 차단.
    store = _store(tmp_path, cooldown_hours_by_style={"SWING": 24.0})
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    later = _expiry(store) + timedelta(minutes=1)  # SWING TTL(5 거래일) 경과 → EXPIRED
    store.advance_all(_mark(100.0), now=later)  # zone(190~205) 밖 → TTL 만 발화
    assert store.active_records() == []
    assert store.enqueue(_breakout_record(style="SWING"), data_quality="OK",
                         now=later + timedelta(hours=7)) is None      # 6h 창이면 풀렸을 시각
    assert store.enqueue(_breakout_record(style="SWING"), data_quality="OK",
                         now=later + timedelta(hours=25)) is not None


def test_cooldown_style_resolver_fallback(tmp_path):
    # 미상/None style → _default(구 SCENARIO_COOLDOWN_HOURS/주입 cooldown_hours) 폴백. SWING 신 키
    # 미설정 시 그 구 키로 폴백(하위호환).
    store = ScenarioQueueStore(  # 구 키 상당(주입 cooldown_hours) = default·SWING 폴백
        tmp_path / "scenario_queue.json", cooldown_hours=48.0)
    assert store._cooldown_hours_for("SWING") == 48.0   # 구 키 폴백(하위호환)
    assert store._cooldown_hours_for(None) == 48.0      # 미상 → default
    assert store._cooldown_hours_for("PORTFOLIO") == 48.0  # 미상 style → default
    assert store._cooldown_hours_for("DAY") == 48.0     # STR-3: DAY 행 삭제 → default 폴백


# ── crash 재로드 파티션 ─────────────────────────────────────────────────────────
def test_crash_reload_partitions(tmp_path):
    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path, approach_pct=0.01, cooldown_hours=24.0)
    # a: WATCH  b: TRIGGERED  c: ENTERED_LEG1. D1: triggering is authority-driven (mark_triggered),
    # not advance's band model. A stays WATCH (never triggered).
    a = store.enqueue(_pullback_record(symbol="A00001"), data_quality="OK", now=_NOW)
    b = store.enqueue(_breakout_record(symbol="B00002"), data_quality="OK", now=_NOW)
    c = store.enqueue(_breakout_record(symbol="C00003", playbook="mb2"), data_quality="OK", now=_NOW)
    store.mark_triggered(b.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())   # B → TRIGGERED
    store.mark_triggered(c.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    store.record_fire(c.scenario_id, LEG1, now=_NOW + timedelta(minutes=5))   # C → ENTERED_LEG1

    # fresh store on same path = crash reload
    reloaded = ScenarioQueueStore(path)
    watching = {r.symbol for r in reloaded.records_watching()}
    reconcile = {r.symbol for r in reloaded.records_pending_reconcile()}
    assert "A00001" in watching                       # WATCH
    assert "B00002" in watching                        # TRIGGERED (pre-position)
    assert reconcile == {"C00003"}                      # ENTERED_LEG1 → 대조 대기
    assert a.scenario_id and b.scenario_id


# ── corrupt 격리(레코드) / fail-loud(파일) ──────────────────────────────────────
def test_per_record_corrupt_isolation(tmp_path):
    import json

    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path)
    good = store.enqueue(_pullback_record(symbol="G00001"), data_quality="OK", now=_NOW)
    # inject a corrupt record dict alongside the good one
    raw = json.loads(path.read_text(encoding="utf-8"))
    raw["records"].append({"symbol": "BAD", "playbook": "p"})   # missing entry1/stop → deser fails
    path.write_text(json.dumps(raw))
    survivors = ScenarioQueueStore(path).active_records()
    assert [r.symbol for r in survivors] == ["G00001"]
    assert good.scenario_id


def test_whole_file_corrupt_fail_loud(tmp_path):
    path = tmp_path / "scenario_queue.json"
    path.write_text("{ this is not valid json ")
    with pytest.raises(ScenarioStoreError) as excinfo:
        ScenarioQueueStore(path).active_records()
    # S10-c: 진짜 손상은 여전히 corrupt 다 — 경합 어휘로 새지 않는다.
    assert not isinstance(excinfo.value, ScenarioStoreUnavailableError)
    assert "corrupt" in str(excinfo.value)


# ── S10-c: 파일 경합(Windows 공유 위반) ≠ 손상 ──────────────────────────────────
# 9/4 실가동 재현: 큐 판독의 [Errno 13] Permission denied 가 "scenario_queue file corrupt" 로
# 분류돼 surface_intake 판독 실패와 감독 대상 크래시·재기동을 만들었다.

def test_transient_permission_denied_is_retried_then_succeeds(tmp_path, monkeypatch):
    from stockbot.shared.utils import atomic_json

    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path, lock_path=tmp_path / "q.lock")
    store.enqueue(_pullback_record(symbol="G00001"), data_quality="OK", now=_NOW)

    real_open = atomic_json.Path.open
    calls = {"n": 0}

    def flaky_open(self, *args, **kwargs):
        if self == path:
            calls["n"] += 1
            if calls["n"] < 3:      # 다른 프로세스가 잠깐 쥐고 있는 구간
                raise PermissionError(13, "Permission denied")
        return real_open(self, *args, **kwargs)

    monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
    monkeypatch.setattr(atomic_json.Path, "open", flaky_open)
    monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)

    assert [r.symbol for r in ScenarioQueueStore(
        path, lock_path=tmp_path / "q.lock").active_records()] == ["G00001"]
    assert calls["n"] == 3


def test_permission_denied_exhaustion_is_unavailable_not_corrupt(tmp_path, monkeypatch):
    from stockbot.shared.utils import atomic_json

    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path, lock_path=tmp_path / "q.lock")
    store.enqueue(_pullback_record(symbol="G00001"), data_quality="OK", now=_NOW)

    real_open = atomic_json.Path.open

    def always_denied(self, *args, **kwargs):
        if self == path:
            raise PermissionError(13, "Permission denied")
        return real_open(self, *args, **kwargs)

    monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
    monkeypatch.setattr(atomic_json.Path, "open", always_denied)
    monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)

    with pytest.raises(ScenarioStoreUnavailableError) as excinfo:
        ScenarioQueueStore(path, lock_path=tmp_path / "q.lock").active_records()
    message = str(excinfo.value)
    assert "TRANSIENT_ACCESS_DENIED" in message
    assert "corrupt" not in message
    # 하위형이라 기존 fail-soft 소비자(observe_loop·surface_export·scan_orchestrator)는 무변경.
    assert isinstance(excinfo.value, ScenarioStoreError)


# ── F6-1: state↔fired_legs coherence (deser guard) ──────────────────────────────
def test_pre_position_with_fired_legs_rejected():
    # A pre-position record carrying a fire marker is a safety contradiction (the abort-evict guard
    # keys on fired_legs) → refuse at construction.
    with pytest.raises(ScenarioRecordError):
        _breakout_record(state=ScenarioState.TRIGGERED, fired_legs=(LEG1,))


def test_in_position_without_fired_legs_rejected():
    # An ENTERED_* record with NO fire marker would be wrongly abortable (unprotected orphan) → refuse.
    with pytest.raises(ScenarioRecordError):
        _breakout_record(state=ScenarioState.ENTERED_LEG1, fired_legs=())


def test_incoherent_record_evicted_on_read(tmp_path):
    import json

    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path)
    good = store.enqueue(_pullback_record(symbol="G00001"), data_quality="OK", now=_NOW)
    # TRIGGERED (pre-position) with a fire marker = incoherent → per-record evict at deser.
    raw = json.loads(path.read_text(encoding="utf-8"))
    bad = good.to_dict()
    bad["symbol"] = "BAD001"
    bad["scenario_id"] = "bad-id"
    bad["state"] = ScenarioState.TRIGGERED.value
    bad["fired_legs"] = [LEG1]
    raw["records"].append(bad)
    path.write_text(json.dumps(raw))

    reloaded = ScenarioQueueStore(path)
    survivors = reloaded.active_records()
    assert [r.symbol for r in survivors] == ["G00001"]           # incoherent record evicted
    assert reloaded.last_read_evicted() == 1                     # F6-3 health signal


def test_last_read_evicted_zero_on_clean_read(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    assert store.active_records()
    assert store.last_read_evicted() == 0


def test_missing_file_is_empty(tmp_path):
    store = ScenarioQueueStore(tmp_path / "nope.json")
    assert store.active_records() == []
    assert store.records_watching() == []


def test_reset_clears(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_pullback_record(), data_quality="OK", now=_NOW)
    assert store.active_records()
    store.reset()
    assert store.active_records() == []


# ── C1c 리테스트 2-phase 래치 (RETEST_ARMED) ─────────────────────────────────────
_BUF = 0.5
_TOL = 0.5


def test_retest_armed_pre_position_and_legal_transitions():
    """RETEST_ARMED = pre-position·additive 전이(WATCH|APPROACH→RETEST_ARMED·→{TRIGGERED,ABORT,EXPIRE})."""
    assert is_legal_transition(ScenarioState.WATCH, ScenarioState.RETEST_ARMED)
    assert is_legal_transition(ScenarioState.APPROACH, ScenarioState.RETEST_ARMED)
    assert is_legal_transition(ScenarioState.RETEST_ARMED, ScenarioState.TRIGGERED)
    assert is_legal_transition(ScenarioState.RETEST_ARMED, ScenarioState.ABORTED)
    assert is_legal_transition(ScenarioState.RETEST_ARMED, ScenarioState.EXPIRED)
    # 불법: 리테스트는 TRIGGERED 경유 발주(직접 체결 금지)·IN_BAND 는 밴드 경로(래치 아님).
    assert not is_legal_transition(ScenarioState.RETEST_ARMED, ScenarioState.ENTERED_LEG1)
    assert not is_legal_transition(ScenarioState.IN_BAND, ScenarioState.RETEST_ARMED)


def test_retest_advance_swing_breakout_latches_then_triggers():
    # WATCH + 종가 돌파(close=202 > 200*1.005=201.0) → RETEST_ARMED
    w = replace(_breakout_record(style="SWING"), state=ScenarioState.WATCH)
    assert _retest_advance(w, 202.0, 201.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is ScenarioState.RETEST_ARMED
    # APPROACH(zone 근접 라벨 후) + 종가 돌파도 동일 래치
    ap = replace(_breakout_record(style="SWING"), state=ScenarioState.APPROACH)
    assert _retest_advance(ap, 202.0, 201.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is ScenarioState.RETEST_ARMED
    # RETEST_ARMED + 되돌림 홀드(low=200.5 터치·close=201 >= 200) → TRIGGERED
    a = replace(_breakout_record(style="SWING"), state=ScenarioState.RETEST_ARMED)
    assert _retest_advance(a, 201.0, 200.5, buffer_pct=_BUF, tol_pct=_TOL)[0] is ScenarioState.TRIGGERED


def test_retest_advance_no_break_no_retest_returns_none():
    w = replace(_breakout_record(style="SWING"), state=ScenarioState.WATCH)
    assert _retest_advance(w, 200.5, 200.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is None  # 미돌파
    assert _retest_advance(w, None, None, buffer_pct=_BUF, tol_pct=_TOL)[0] is None    # 데이터 부재
    a = replace(_breakout_record(style="SWING"), state=ScenarioState.RETEST_ARMED)
    assert _retest_advance(a, 215.0, 210.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is None  # 고공행진(리테스트 무)


def test_retest_advance_gated_to_swing_breakout():
    # style 미상(구 레코드·필드 부재) 돌파 = 게이트 아웃 — 래치는 SWING 지평만 연다.
    unknown = replace(_breakout_record(style=None), state=ScenarioState.WATCH)
    assert _retest_advance(unknown, 202.0, 201.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is None
    # pullback(비돌파 archetype) = 게이트 아웃
    pb = replace(_pullback_record(style="SWING"), state=ScenarioState.WATCH)
    assert _retest_advance(pb, 202.0, 201.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is None


def test_advance_retest_store_full_flow(tmp_path):
    """store.advance_retest: WATCH →(종가돌파) RETEST_ARMED →(되돌림홀드) TRIGGERED. 전이로 검증."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    t1 = store.advance_retest(lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert len(t1) == 1
    assert t1[0].from_state is ScenarioState.WATCH and t1[0].to_state is ScenarioState.RETEST_ARMED
    t2 = store.advance_retest(lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert len(t2) == 1
    assert t2[0].from_state is ScenarioState.RETEST_ARMED and t2[0].to_state is ScenarioState.TRIGGERED


def test_retest_advance_armed_close_below_level_aborts():
    # A-4: RETEST_ARMED + 종가확정 하방 무효화(close=198 < 200*(1-0.005)=199.0) → ABORTED
    a = replace(_breakout_record(style="SWING"), state=ScenarioState.RETEST_ARMED)
    assert _retest_advance(a, 198.0, 197.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is ScenarioState.ABORTED
    # 경계: close 가 버퍼 안(199.5 >= 199.0)이면 아직 홀드 → 무효화 아님(None)
    assert _retest_advance(a, 199.5, 199.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is None
    # 홀드가 무효화보다 우선(상호배타지만 확인): 되돌림 홀드면 TRIGGERED
    assert _retest_advance(a, 201.0, 200.5, buffer_pct=_BUF, tol_pct=_TOL)[0] is ScenarioState.TRIGGERED
    # WATCH/APPROACH 는 하방 무효화 판정 대상 아님(래치 전 = 돌파만 관측) → None
    w = replace(_breakout_record(style="SWING"), state=ScenarioState.WATCH)
    assert _retest_advance(w, 198.0, 197.0, buffer_pct=_BUF, tol_pct=_TOL)[0] is None


def test_advance_retest_store_armed_abort_evicts_and_cooldowns(tmp_path):
    """store.advance_retest: RETEST_ARMED →(종가 하방 무효화) ABORTED — evict + 쿨다운 + 재적재 차단(A-4)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    store.advance_retest(lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED
    t = store.advance_retest(lambda s: (198.0, 197.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert len(t) == 1
    assert t[0].from_state is ScenarioState.RETEST_ARMED and t[0].to_state is ScenarioState.ABORTED
    # terminal → evict(큐에서 사라짐) + 쿨다운 기록
    assert store.active_records() == []
    assert "000660|momentum_breakout" in store.cooldowns(now=_NOW + timedelta(minutes=1))
    # 쿨다운 창 안 재적재 차단(churn 방지)
    assert store.enqueue(_breakout_record(style="SWING"), data_quality="OK",
                         now=_NOW + timedelta(hours=1)) is None


@dataclass(frozen=True)
class _MBar:
    """확정 분봉 stub (RetestBar 프로토콜 — advance_retest bars_fn 용)."""

    open: float
    high: float
    low: float
    close: float


def _arm(store):
    """WATCH → RETEST_ARMED 로 래치(종가 돌파). 이후 홀드 판정 테스트의 공통 준비."""
    store.advance_retest(lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED


def test_advance_retest_bars_fn_none_reason_byte_identical(tmp_path):
    """bars_fn None(기존 배선) = 세션 스칼라 폴백 = reason 'c1c_retest'(byte-identical)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    t = store.advance_retest(lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert len(t) == 1 and t[0].to_state is ScenarioState.TRIGGERED
    assert t[0].reason == "c1c_retest"  # 분봉 미배선 → 근사 provenance = 기존 reason


def test_advance_retest_minute_confirmed_hold_triggers(tmp_path):
    """분봉 버퍼가 되돌림 터치(min low 199.6 ≤ 201.0) + N봉 종가 유지(level=200) → TRIGGERED,
    reason 'c1c_retest_minute'(측정 스탬프)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    bars = [_MBar(201, 203, 199.6, 201.5), _MBar(201.5, 202, 200.1, 200.4)]  # 터치 + 2봉 close>=200
    # 세션 스칼라는 되돌림 미형성(low=205)이라 근사로는 미확인 — 분봉 터치+홀드가 확증.
    t = store.advance_retest(
        lambda s: (201.0, 205.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: bars, hold_n=2, wick_body_ratio=1.0,
    )
    assert len(t) == 1 and t[0].to_state is ScenarioState.TRIGGERED
    assert t[0].reason == "c1c_retest_minute"


def test_advance_retest_minute_hold_without_touch_is_not_confirmed(tmp_path):
    """S2 lock(anti-chase): 되돌림 터치 없이 "돌파 후 고공 유지"만으로는 분봉 확증 금지.

    전 봉 low > level*(1+tol)=201.0 (되돌림 없음) ∧ 2봉 종가 유지 → hold True 이나 touched False
    → 미확증(래치 유지). wick 도 터치 부재라 가점 없음 — 폴백 근사(touched AND held)와 semantics 정합."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    bars = [_MBar(205, 206, 203.5, 205.5), _MBar(205.5, 206.5, 204.5, 206.0)]  # 고공행진(터치 0)
    t = store.advance_retest(
        lambda s: (206.0, 210.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: bars, hold_n=2, wick_body_ratio=1.0,
    )
    assert t == []  # 터치 없는 홀드 = 추격 → 확증 금지(억제 방향)
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED


def test_advance_retest_minute_rejection_wick_additive(tmp_path):
    """홀드는 실패해도(1봉만) rejection_wick pin-bar 참이면 가점 OR 로 확증(minute)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    # 단일 pin-bar: low=199.6 터치(level 200·tol 0.5%→201.0), close=201 홀드, 하단윅=200.5-199.6=0.9 >= 몸통 0.5.
    bars = [_MBar(200.5, 201.5, 199.6, 201.0)]  # hold_n=2 → hold None, wick True
    t = store.advance_retest(
        lambda s: (201.0, 205.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: bars, hold_n=2, wick_body_ratio=1.0,
    )
    assert len(t) == 1 and t[0].to_state is ScenarioState.TRIGGERED
    assert t[0].reason == "c1c_retest_minute"


def test_advance_retest_minute_suppresses_when_no_confirmed_evidence(tmp_path):
    """품질 방향: 분봉 홀드·윅 모두 실패면 근사가 확증하려던 것도 TRIGGERED 안 됨(확정봉 우선)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    # 분봉 2봉 종가 199.x < 200 (홀드 False)·pin 아님(윅 짧음) → minute 판정 미확인.
    bars = [_MBar(200, 200.5, 199.0, 199.5), _MBar(199.5, 199.8, 199.0, 199.2)]
    # 세션 스칼라만 보면 (close=201, low=200.5) 확증 조건이나, 분봉 버퍼가 있으면 확정봉 우선 → 미확증.
    t = store.advance_retest(
        lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: bars, hold_n=2, wick_body_ratio=1.0,
    )
    assert t == []  # 확정봉 증거 부족 → 전이 없음(래치 유지)
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED


def test_advance_retest_empty_buffer_falls_back_to_approx(tmp_path):
    """분봉 버퍼 빈손(fetch 실패/미개장) → 세션 스칼라 근사 폴백 = reason 'c1c_retest'."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    t = store.advance_retest(
        lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: [], hold_n=2, wick_body_ratio=1.0,
    )
    assert len(t) == 1 and t[0].to_state is ScenarioState.TRIGGERED
    assert t[0].reason == "c1c_retest"  # 빈 버퍼 = 폴백 provenance


# ── W3-T4a: 버퍼 부재가 **확정 결손**일 때는 근사 폴백 금지(조용한 폴백 = 거짓 정상) ──────────


def test_advance_retest_degraded_empty_buffer_withholds_approx_confirmation(tmp_path):
    """FETCH_FAILED/SERIES_TRUNCATED 로 버퍼가 빈 것이면 세션 스칼라 근사로 확증하지 않는다.

    같은 스칼라((201.0, 200.5) = touched AND held)로 degraded=False 면 TRIGGERED 라는 것을 짝으로
    확인해, 이 억제가 '원래 확증되던 것'을 보류시킨 것임을 증명한다(뮤테이션 대조군)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    _arm(store)
    t = store.advance_retest(
        lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: None, bars_degraded_fn=lambda s: True,
    )
    assert t == []                                                    # 전이 0(보류)
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED  # 래치는 살아 있음
    # 대조군: 같은 입력 + degraded False → 종전 근사 확증(byte-identical 경로).
    t2 = store.advance_retest(
        lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: None, bars_degraded_fn=lambda s: False,
    )
    assert len(t2) == 1 and t2[0].to_state is ScenarioState.TRIGGERED
    assert t2[0].reason == "c1c_retest"


def test_advance_retest_degraded_fn_queried_only_when_armed_and_buffer_empty(tmp_path):
    """조회 예산·경계: 무결성은 **RETEST_ARMED ∧ 버퍼 부재**(= 근사 폴백 직전)에서만 묻는다.

    WATCH 돌파 관측(스칼라)·확정봉 보유 판정은 물을 이유가 없다(버퍼가 있으면 확정봉이 이긴다)."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    asked: list[str] = []

    def _degraded(sym: str) -> bool:
        asked.append(sym)
        return True

    # WATCH → 돌파 래치만(무결성 조회 0)
    store.advance_retest(
        lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: None, bars_degraded_fn=_degraded,
    )
    assert asked == []
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED
    # RETEST_ARMED + 확정봉 버퍼 보유 → 확정봉 판정(무결성 조회 0)
    bars = [_MBar(201, 203, 199.6, 201.5), _MBar(201.5, 202, 200.1, 200.4)]
    t = store.advance_retest(
        lambda s: (201.0, 205.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: bars, bars_degraded_fn=_degraded, hold_n=2, wick_body_ratio=1.0,
    )
    assert asked == []
    assert len(t) == 1 and t[0].reason == "c1c_retest_minute"


def test_advance_retest_degraded_still_allows_break_latch_and_abort(tmp_path):
    """과차단 금지: 돌파 래치(WATCH→ARMED)와 하방 무효화(→ABORTED)는 스칼라 close 판정이라
    분봉 무결성과 무관하다 — degraded 를 항상 True 로 줘도 둘 다 그대로 동작해야 한다."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    def always(_sym: str) -> bool:
        return True

    store.advance_retest(
        lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: None, bars_degraded_fn=always,
    )
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED
    t = store.advance_retest(
        lambda s: (198.0, 197.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=lambda s: None, bars_degraded_fn=always,
    )
    assert len(t) == 1 and t[0].to_state is ScenarioState.ABORTED


def test_retest_hold_verdict_degraded_provenance_is_honest():
    """provenance 락: 확정 결손 보류는 ``bar_integrity_degraded`` 로 표기된다 —
    ``intraday_approx``(근사로 판정했다)로 실리면 원장이 거짓말을 한다."""
    args = {"tol_pct": _TOL, "hold_n": 2, "wick_body_ratio": 1.0}
    assert _retest_hold_verdict(200.0, 201.0, 200.5, None, bars_degraded=True, **args) == (
        False, SEM_BAR_INTEGRITY_DEGRADED,
    )
    # 결손이 아니면(분봉 미지원 feed·무거래) 종전 근사 판정 그대로.
    assert _retest_hold_verdict(200.0, 201.0, 200.5, None, bars_degraded=False, **args) == (
        True, SEM_INTRADAY_APPROX,
    )
    # 기본값 미주입 = 기존 호출부 byte-identical.
    assert _retest_hold_verdict(200.0, 201.0, 200.5, None, **args) == (True, SEM_INTRADAY_APPROX)


def test_advance_retest_bars_fn_only_called_for_armed(tmp_path):
    """rate-limit 예산: bars_fn(분봉 fetch)은 RETEST_ARMED 심볼만 호출 — WATCH/APPROACH 돌파 관측은 스칼라만."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)  # WATCH
    called: list[str] = []

    def _bars(sym: str):
        called.append(sym)
        return None

    # WATCH → 돌파 관측만(bars_fn 미호출)
    store.advance_retest(
        lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=_bars, hold_n=2, wick_body_ratio=1.0,
    )
    assert called == []  # WATCH/APPROACH 에서 분봉 fetch 0
    # 이제 RETEST_ARMED → 홀드 판정에서만 bars_fn 호출
    store.advance_retest(
        lambda s: (201.0, 200.5), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW,
        bars_fn=_bars, hold_n=2, wick_body_ratio=1.0,
    )
    assert called == ["000660"]  # armed 심볼 1회만


def test_advance_retest_leaves_non_swing_breakout_untouched(tmp_path):
    """live-inert proxy: style 미상 돌파·눌림은 래치 안 됨(전이 0) — RETEST_ARMED 는 swing 돌파만."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style=None), data_quality="OK", now=_NOW)
    store.enqueue(_pullback_record(style="SWING", symbol="005930"), data_quality="OK", now=_NOW)
    t = store.advance_retest(lambda s: (300.0, 90.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    assert t == []


def test_advance_all_expires_stale_retest_armed(tmp_path):
    """RETEST_ARMED 도 TTL 만료(래치 무한 잔존 방지) — advance_all 이 EXPIRED 로 evict."""
    store = _store(tmp_path)
    store.enqueue(_breakout_record(style="SWING"), data_quality="OK", now=_NOW)
    store.advance_retest(lambda s: (202.0, 201.0), buffer_pct=_BUF, tol_pct=_TOL, now=_NOW)
    later = _NOW + timedelta(hours=200)  # SWING TTL=120h 경과
    trans = store.advance_all(lambda s: 201.0, now=later)
    assert any(
        t.from_state is ScenarioState.RETEST_ARMED and t.to_state is ScenarioState.EXPIRED
        for t in trans
    )


# ── W7-1a: ScenarioRecord.origin (lane 축) ───────────────────────────────────────
def test_origin_defaults_to_scan():
    """origin 미지정 = "scan" 기본(스캔 산출 후보의 lane 축)."""
    assert _pullback_record().origin == "scan"


def test_origin_roundtrip_to_from_dict():
    """origin 이 to_dict/from_dict 왕복에서 보존."""
    rec = _pullback_record(origin="watchlist")
    back = ScenarioRecord.from_dict(rec.to_dict())
    assert back.origin == "watchlist"


def test_origin_absent_in_legacy_record_defaults_scan():
    """W7-1a 하위호환: origin 키가 없는 구 레코드(pre-W7 scenario_queue.json) 로드 시 "scan" 기본."""
    d = _pullback_record().to_dict()
    del d["origin"]  # pre-W7 영속 레코드 모사
    back = ScenarioRecord.from_dict(d)
    assert back.origin == "scan"


def test_origin_invalid_value_rejected():
    """도메인 밖 origin = ScenarioRecordError(fail-loud·corrupt evict)."""
    with pytest.raises(ScenarioRecordError):
        _pullback_record(origin="bogus")


def test_enqueue_idempotent_update_preserves_origin(tmp_path):
    """활성 중복 idempotent 갱신 시 기존 레코드의 origin 보존(scenario_id/state 동일 취급)."""
    store = _store(tmp_path)
    first = store.enqueue(_pullback_record(origin="watchlist"), data_quality="OK", now=_NOW)
    assert first.origin == "watchlist"
    # 같은 (symbol, playbook) 를 origin="scan" 으로 재적재 → 좌표는 갱신되나 origin 은 보존.
    second = store.enqueue(
        _pullback_record(origin="scan", entry1=101.0), data_quality="OK", now=_NOW
    )
    assert second.scenario_id == first.scenario_id
    assert second.origin == "watchlist"  # 기존 origin 보존


# ── W7 병합 규칙 ⓐ coord_source 라벨 정합 + ⓑ raise-only stop max ─────────────────
def test_enqueue_merge_takes_incoming_coord_source(tmp_path):
    """W7 ⓐ: pre-position 활성 중복 갱신 시 coord_source = incoming 값 채택(라벨 정합).

    rescue 적재 후 scan re-enqueue 는 좌표가 scan-fresh 이므로 라벨도 scan 이어야 정직(구 승격-only
    규칙은 좌표는 scan 인데 라벨만 rescue 로 남는 contract-lie 를 만들었다)."""
    store = _store(tmp_path)
    first = store.enqueue(
        _pullback_record(coord_source="intraday_rescue"), data_quality="OK", now=_NOW
    )
    assert first.coord_source == "intraday_rescue"
    second = store.enqueue(
        _pullback_record(coord_source="scan", entry1=101.0), data_quality="OK",
        now=_NOW + timedelta(minutes=5),
    )
    assert second.scenario_id == first.scenario_id
    assert second.coord_source == "scan"   # incoming 라벨 채택(contract-lie 해소)
    assert second.entry1 == 101.0


def test_enqueue_merge_preserves_raised_stop(tmp_path):
    """W7 ⓑ: 관리층(rewrite_preentry)이 올린 stop 을 enqueue 좌표-refresh 가 파일 원본으로 되돌리지
    않는다 — stop = max(기존, incoming)."""
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(stop=90.0), data_quality="OK", now=_NOW)
    store.rewrite_preentry(enq.scenario_id, stop=92.0, now=_NOW + timedelta(minutes=1))
    # re-intake 파일 원본(stop=90) 재적재 → max 로 92 보존
    merged = store.enqueue(
        _pullback_record(stop=90.0), data_quality="OK", now=_NOW + timedelta(minutes=5)
    )
    assert merged.stop == 92.0


def test_enqueue_merge_accepts_higher_incoming_stop(tmp_path):
    """incoming stop 이 더 높으면 그 값 채택(raise-only max — 상향은 언제나 이긴다)."""
    store = _store(tmp_path)
    store.enqueue(_pullback_record(stop=90.0), data_quality="OK", now=_NOW)
    merged = store.enqueue(
        _pullback_record(stop=93.0), data_quality="OK", now=_NOW + timedelta(minutes=5)
    )
    assert merged.stop == 93.0


def test_enqueue_merge_stop_max_invalidates_leg2(tmp_path):
    """max 병합 stop 이 incoming entry2 위로 올라서면 rewrite 와 동일 규칙(leg2 무효화 + plan_risk 재계산)."""
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(stop=90.0), data_quality="OK", now=_NOW)
    # 관리층 raise → stop 96(>= entry2 95) → 기존 레코드 leg2 무효화됨
    store.rewrite_preentry(enq.scenario_id, stop=96.0, now=_NOW + timedelta(minutes=1))
    # incoming = fresh 파일 좌표(entry2=95·사이징 有) → max(96,90)=96 → 병합 후 leg2 무효화
    merged = store.enqueue(
        _pullback_record(stop=90.0, entry1=100.0, entry2=95.0,
                         plan_qty_leg1=10, plan_qty_leg2=10, plan_risk_krw=100000.0),
        data_quality="OK", now=_NOW + timedelta(minutes=5),
    )
    assert merged.stop == 96.0
    assert merged.entry2 is None
    assert merged.plan_qty_leg2 is None
    assert merged.plan_risk_krw == 10 * (100.0 - 96.0)   # leg1-only 재계산


def test_enqueue_merge_stop_not_raised_above_incoming_entry1(tmp_path):
    """max 가 incoming entry1 위/같음(다른 좌표계·fresh entry1 이 낮음)이면 raise 적용 불가 →
    incoming stop 유지(base 불변식 stop < entry1 보존)."""
    store = _store(tmp_path)
    enq = store.enqueue(_pullback_record(stop=90.0, entry1=100.0), data_quality="OK", now=_NOW)
    store.rewrite_preentry(enq.scenario_id, stop=98.0, now=_NOW + timedelta(minutes=1))  # 기존 stop 98
    # incoming: 완전히 낮은 좌표계(entry1=95) → max(98,88)=98 >= 95 → clamp to 88
    merged = store.enqueue(
        _pullback_record(stop=88.0, entry1=95.0, entry2=92.0, target=110.0, zone_lo=93.0, zone_hi=96.0),
        data_quality="OK", now=_NOW + timedelta(minutes=5),
    )
    assert merged.stop == 88.0     # raise 미적용(98 >= 95)
    assert merged.entry1 == 95.0
    assert merged.entry2 == 92.0   # 88 < 92 → 보존


def test_enqueue_merge_with_position_unchanged(tmp_path):
    """포지션 有(fired_legs) 분기는 현행 그대로 — 좌표/stop/coord_source 전부 불변(라이브 stop 보호)."""
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(coord_source="intraday_rescue"), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=2))
    dup = store.enqueue(
        _breakout_record(coord_source="scan", stop=195.0, entry1=210.0),
        data_quality="OK", now=_NOW + timedelta(minutes=3),
    )
    assert dup.fired_legs == (LEG1,)
    assert dup.stop == 180.0                    # 좌표 불변(라이브 소유)
    assert dup.entry1 == 200.0
    assert dup.coord_source == "intraday_rescue"  # 기존 보존


def test_two_store_instances_flock_serialize_concurrent_enqueue(tmp_path):
    """flock 불변식: 두 스토어 인스턴스(재-intake 스레드 vs 루프)가 같은 큐 파일에 동시 enqueue 해도
    read-modify-write 가 cross-process fcntl 락으로 직렬화돼 lost-update 0(전 심볼 보존)."""
    import threading

    path = tmp_path / "scenario_queue.json"
    store_a = ScenarioQueueStore(path)
    store_b = ScenarioQueueStore(path)
    barrier = threading.Barrier(2)

    def worker(store, prefix):
        barrier.wait()  # 최대 경합
        for i in range(20):
            sym = f"{prefix}{i:04d}"
            store.enqueue(
                _breakout_record(symbol=sym, candidate_view=_view(sym)),
                data_quality="OK", now=_NOW,
            )

    ta = threading.Thread(target=worker, args=(store_a, "A"))
    tb = threading.Thread(target=worker, args=(store_b, "B"))
    ta.start()
    tb.start()
    ta.join()
    tb.join()
    final = ScenarioQueueStore(path)
    symbols = {r.symbol for r in final.active_records()}
    assert len(symbols) == 40   # lost-update 없음(직렬화 안 되면 클로버로 40 미만)


# ── 시세 폴링 심볼 = non-terminal 전체(SUBMITTED 포함) · 리로더는 pre-position only ──────
# ⚠️ 실사고 2회(2026-07-20 스윙-후보이탈 · 2026-07-22 SUBMITTED 좀비): 폴링 심볼을 pre-position
# only 로 잡아 종목이 SUBMITTED 가 되면 시세 갱신 정지 → shadow 체결 판정 불가 → 좀비. 두 소비자
# (폴링 vs 재진입 리로더)가 같은 소스를 쓰던 게 원인 — 아래가 그 분리를 못박는다.
def test_submitted_symbol_stays_in_polling_but_out_of_reloader(tmp_path):
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))

    # 전제: 이 레코드는 실제로 SUBMITTED_LEG1 이다(제출됨·미체결).
    sym = _breakout_record().symbol
    assert store.active_records()[0].state is ScenarioState.SUBMITTED_LEG1

    # 폴링 = SUBMITTED 를 포함해야 한다(시세 계속 받아야 체결 판정·현재가·트리거가 산다).
    assert sym in store.symbols_live_for_polling()

    # 재진입 리로더(records_watching) = pre-position only 라 SUBMITTED 를 절대 포함하지 않는다
    # (double-fire 방지 — 체결/제출 레코드를 신규 진입 후보로 재투입하면 중복발주).
    assert sym not in {r.symbol for r in store.records_watching()}

    # fire 라우팅(records_fireable · SH-8.19) = SUBMITTED_LEG1 을 **포함**해야 leg2 시도가 큐
    # idempotency 를 탄다. 재투입(records_watching)과 물리 분리 — fireable 확대가 재투입에 안 샌다.
    assert sym in {r.symbol for r in store.records_fireable()}


def test_records_fireable_includes_both_submitted_but_excludes_terminal(tmp_path):
    """fire 라우팅 = fire 재시도를 큐가 판정해야 하는 상태(pre-position + SUBMITTED_LEG1·LEG2).

    ⚠️ SH-8.19b E2E 가 잡음: SUBMITTED_LEG2 를 제외하면, 첫 leg2 fire 후 side_map 에서 빠져 **leg2
    재시도(마커 유실 등)가 다시 우회**한다. record_fire idempotency(이미 fired→newly=False)를 태우려면
    SUBMITTED_LEG2 도 매핑돼 있어야 한다. terminal(ABORTED/EXPIRED/MANAGED)만 제외한다."""
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=2)).isoformat())
    store.record_fire(enq.scenario_id, LEG1, now=_NOW + timedelta(minutes=3))
    sym = _breakout_record().symbol
    assert sym in {r.symbol for r in store.records_fireable()}   # SUBMITTED_LEG1 = 포함

    store.record_fire(enq.scenario_id, LEG2, now=_NOW + timedelta(minutes=4))
    assert store.active_records()[0].state is ScenarioState.SUBMITTED_LEG2
    assert sym in {r.symbol for r in store.records_fireable()}   # SUBMITTED_LEG2 = **포함**(재시도 방어)

    # terminal(MANAGED handoff)로 가면 제외 — fire 재시도 대상 아님.
    store.handoff_to_manage(enq.scenario_id, now=_NOW + timedelta(minutes=5))
    assert sym not in {r.symbol for r in store.records_fireable()}


def test_polling_symbols_excludes_terminal(tmp_path):
    """청산·만료(terminal)된 시나리오는 폴링에서 빠진다(불필요한 시세 콜 방지)."""
    store = _store(tmp_path)
    enq = store.enqueue(_breakout_record(), data_quality="OK", now=_NOW)
    # WATCH(pre-position·미체결) → abort_preentry 로 ABORTED terminal.
    aborted = store.abort_preentry(enq.scenario_id, now=_NOW + timedelta(minutes=1))
    assert aborted is not None and aborted.to_state is ScenarioState.ABORTED

    assert _breakout_record().symbol not in store.symbols_live_for_polling()
