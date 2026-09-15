"""DK-18 S3: 쿨다운 앵커 SSOT · RVOL 정직성(UNKNOWN) · 미분류 타입 · pre-entry 원장 계약.

- 쿨다운: 앵커를 영속해 style 역산 드리프트를 없애고, 같은 세션/익일 새 증거가 통과하는지 잠근다.
- RVOL: 측정 불가(None·0)는 WEAK 가 아니라 UNKNOWN 이고, 표본 풀에 들어가지 않는다.
- 미분류 candidate_type: 빈 문자열이 명시 라벨로 정규화된다.
- pre-entry ABORT 가 band 원장과 같은 형상으로 배출된다.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta

from stockbot.entry.activation.activation_engine import ActivationEngine
from stockbot.entry.activation.models import (
    ActivationContext,
    ActivationState,
    ConditionOutcome,
)
from stockbot.entry.activation.rvol_band import (
    UNCLASSIFIED_TYPE,
    RvolBand,
    RvolBandClassifier,
    normalize_candidate_type,
)
from stockbot.entry.watch.models import Archetype
from stockbot.scenario.scenario_queue import (
    BandTransitionRecord,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateEvidence,
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_NOW = datetime(2026, 9, 3, 0, 0, tzinfo=UTC)


def _view(pit: str | None = None) -> CandidateItem:
    evidence = None
    if pit is not None:
        evidence = CandidateEvidence(
            candidate_id="run:000370", scan_run_id="run", symbol="000370", market="KR",
            selection_rank=1, display_rank=1, origin="UNIVERSE_SCAN", pit_cutoff=pit,
            feature_revision="git:test", bar_revision="krx:000370:2026-09-02",
        )
    return CandidateItem(
        symbol="000370", rank=1, context_score=50.0, intraday_potential_score=50.0,
        swing_context_score=50.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=8000.0), activation_required=(), risk_flags=(),
        engine_votes=(), candidate_evidence=evidence,
    )


def _pullback(pit: str | None = None, style: str = "SWING") -> ScenarioRecord:
    return ScenarioRecord(
        symbol="000370", playbook="SWING_PULLBACK_BUY", archetype=Archetype.PULLBACK,
        entry1=8980.0, stop=8790.0, candidate_view=_view(pit), style=style,
    )


# ── 쿨다운 앵커 ────────────────────────────────────────────────────────────────
def _abort_once(store: ScenarioQueueStore, at: datetime, pit: str) -> None:
    store.enqueue(_pullback(pit), now=at - timedelta(seconds=1))
    trs = store.advance_band(lambda _s: 8000.0, now=at)
    assert [t.to_state for t in trs] == [ScenarioState.ABORTED]


def test_cooldown_anchor_is_persisted_next_to_the_expiry(tmp_path):
    p = tmp_path / "q.json"
    store = ScenarioQueueStore(p)
    at = _NOW
    _abort_once(store, at, pit="2026-09-02T22:00:00+00:00")
    raw = json.loads(p.read_text(encoding="utf-8"))
    key = "000370|SWING_PULLBACK_BUY"
    assert raw["cooldowns"][key] == (at + timedelta(hours=24)).isoformat()
    # 앵커 = 실제 각인 시각(만료에서 style 로 역산하지 않는다).
    assert raw["cooldown_anchors"][key] == at.isoformat()


def test_same_session_rescan_with_newer_evidence_passes_cooldown(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    _abort_once(store, _NOW, pit="2026-09-02T22:00:00+00:00")
    # 같은 세션 뒤 스캔(증거가 abort 보다 뒤) → 재적재 허용
    later = _NOW + timedelta(hours=2)
    got = store.enqueue(_pullback("2026-09-03T00:30:00+00:00"), now=later)
    assert got is not None
    assert store.active_records()[0].state is ScenarioState.WATCH


def test_next_day_premarket_evidence_passes_cooldown(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    _abort_once(store, _NOW, pit="2026-09-02T22:00:00+00:00")
    # 익일 프리마켓 스캔(만료 이전이지만 증거는 abort 이후) → 통과
    nextday = _NOW + timedelta(hours=23)
    got = store.enqueue(_pullback("2026-09-03T22:30:00+00:00"), now=nextday)
    assert got is not None


def test_same_evidence_rechurn_is_still_blocked(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    _abort_once(store, _NOW, pit="2026-09-02T22:00:00+00:00")
    # 같은 후보 파일 재섭취(증거 시각 동일·abort 이전) → 차단 유지
    got = store.enqueue(
        _pullback("2026-09-02T22:00:00+00:00"), now=_NOW + timedelta(minutes=5)
    )
    assert got is None


def test_anchor_removes_style_derivation_drift(tmp_path):
    """DAY(6h) 각인 뒤 SWING(24h) 재적재: 역산이면 기준선이 18h 어긋나 무조건 통과했다."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_pullback("2026-09-02T22:00:00+00:00", style="SWING"), now=_NOW - timedelta(seconds=1))
    store.advance_band(lambda _s: 8000.0, now=_NOW)  # DAY → 6h 쿨다운, 앵커 _NOW
    # 증거가 abort 이전인 SWING 레코드는 style 이 달라도 차단돼야 한다.
    blocked = store.enqueue(
        _pullback("2026-09-02T21:00:00+00:00", style="SWING"), now=_NOW + timedelta(minutes=1)
    )
    assert blocked is None


def test_expired_cooldown_anchors_at_expiry_not_now(tmp_path):
    p = tmp_path / "q.json"
    store = ScenarioQueueStore(p)
    store.enqueue(_pullback("2026-09-02T22:00:00+00:00"), now=_NOW)
    # TTL 축 = 거래일 하나(STR-16) — 만료 시각은 store 가 정한다(시간 축 주입 폐기).
    expired_at = datetime.fromisoformat(store._compute_expires(_NOW, "SWING"))
    store.advance_all(lambda _s: None, now=expired_at + timedelta(hours=3))
    raw = json.loads(p.read_text(encoding="utf-8"))
    key = "000370|SWING_PULLBACK_BUY"
    assert raw["cooldown_anchors"][key] == expired_at.isoformat()
    assert raw["cooldowns"][key] == (expired_at + timedelta(hours=24)).isoformat()


def test_legacy_file_without_anchors_still_loads(tmp_path):
    """구 파일(앵커 키 부재) = 역산 폴백. 하위호환 회귀 락."""
    p = tmp_path / "q.json"
    p.write_text(
        json.dumps({
            "version": 1,
            "records": [],
            "cooldowns": {"000370|SWING_PULLBACK_BUY": (_NOW + timedelta(hours=24)).isoformat()},
        }),
        encoding="utf-8",
    )
    store = ScenarioQueueStore(p)
    assert "000370|SWING_PULLBACK_BUY" in store.cooldowns(now=_NOW)
    # 역산 기준선 = until - 24h = _NOW. 그보다 앞선 증거는 차단.
    assert store.enqueue(_pullback("2026-09-02T22:00:00+00:00"), now=_NOW) is None


# ── RVOL 정직성 ────────────────────────────────────────────────────────────────
def _classifier(tmp_path) -> RvolBandClassifier:
    return RvolBandClassifier(tmp_path / "rvol_band_log.jsonl")


def test_missing_rvol_is_unknown_not_weak(tmp_path):
    r = _classifier(tmp_path).classify(None, "SWING_BREAKOUT")
    assert r.band is RvolBand.UNKNOWN
    assert r.raw_rvol is None and r.normalized_rvol is None
    assert r.measurable is False


def test_pre_open_zero_rvol_is_unknown_not_weak(tmp_path):
    r = _classifier(tmp_path).classify(0.0, "SWING_BREAKOUT")
    assert r.band is RvolBand.UNKNOWN


def test_real_low_rvol_is_still_weak(tmp_path):
    r = _classifier(tmp_path).classify(0.4, "SWING_BREAKOUT")
    assert r.band is RvolBand.WEAK


def test_unmeasurable_rvol_is_not_recorded_in_the_sample_pool(tmp_path):
    c = _classifier(tmp_path)
    assert c.record(0.0, "SWING_BREAKOUT", "000370", "2026-09-03") is False
    assert c.record(None, "SWING_BREAKOUT", "000370", "2026-09-03") is False
    assert c.sample_count() == 0
    assert c.record(2.5, "SWING_BREAKOUT", "000370", "2026-09-03") is True
    assert c.sample_count() == 1


def test_dedup_is_consumed_only_after_a_real_recording(tmp_path):
    """장전 0 이 그날 유일 표본이 되던 결함(9/3: 157표본 중 125개가 0)의 회귀 락."""
    c = _classifier(tmp_path)
    engine = ActivationEngine(c, {}, {}, trading_date_fn=lambda: "2026-09-03")
    ctx_pre = ActivationContext(
        symbol="000370", candidate_type="SWING_BREAKOUT",
        activation_required=("rvol_confirm",), raw_rvol=0.0,
    )
    engine.evaluate(ctx_pre)          # 장전 0 → 미적재
    assert c.sample_count() == 0
    ctx_live = ActivationContext(
        symbol="000370", candidate_type="SWING_BREAKOUT",
        activation_required=("rvol_confirm",), raw_rvol=3.1,
    )
    engine.evaluate(ctx_live)         # 그날 첫 실측 → 적재
    assert c.sample_count() == 1
    engine.evaluate(ctx_live)         # 이후는 dedup
    assert c.sample_count() == 1


def test_unknown_rvol_is_na_not_fail_and_still_blocks(tmp_path):
    """DK-18 S3: 라벨은 정직해지고(FAIL→NA·WEAK→UNKNOWN) **게이트는 불변**이다.

    비차단 전환은 실측으로 기각했다 — 진입은 세션 게이트를 지나야 하는데 정규장 구간 rvol 결손은
    11,484 중 26건(0.23%)뿐이라 얻는 것이 사실상 없고, ``classify_tier`` 가 ``activated`` 하나로
    HOT 을 주기 때문에 개장 전 전 후보가 HOT 이 되어 적응형 폴 예산이 무너진다(근거 = 모듈 docstring).
    """
    engine = ActivationEngine(
        _classifier(tmp_path), {}, {}, trading_date_fn=lambda: "2026-09-03"
    )
    res = engine.evaluate(ActivationContext(
        symbol="000370", candidate_type="SWING_BREAKOUT",
        activation_required=("rvol_confirm",), raw_rvol=None,
    ))
    # 정직한 라벨: '확인 못함'(NA)이지 '확인했고 미달'(FAIL)이 아니다.
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.NA
    assert res.rvol_band == RvolBand.UNKNOWN.value
    # 게이트 불변: NA 도 PENDING 을 유지한다(structural-0 보존).
    assert res.unmet == ("rvol_confirm",)
    assert res.soft_unmet == ()
    assert res.state is ActivationState.ACTIVATION_PENDING


def test_weak_and_unknown_are_distinguishable_outcomes(tmp_path):
    """둘 다 차단하지만 **사유가 구분**돼야 정책 재론이 가능하다(측정 가능성)."""
    engine = ActivationEngine(
        _classifier(tmp_path), {}, {}, trading_date_fn=lambda: "2026-09-03"
    )
    unknown = engine.evaluate(ActivationContext(
        symbol="000370", candidate_type="SWING_BREAKOUT",
        activation_required=("rvol_confirm",), raw_rvol=0.0,
    ))
    weak = engine.evaluate(ActivationContext(
        symbol="000371", candidate_type="SWING_BREAKOUT",
        activation_required=("rvol_confirm",), raw_rvol=0.4,
    ))
    assert unknown.rvol_band == RvolBand.UNKNOWN.value
    assert unknown.outcomes["rvol_confirm"] is ConditionOutcome.NA
    assert weak.rvol_band == RvolBand.WEAK.value
    assert weak.outcomes["rvol_confirm"] is ConditionOutcome.FAIL


def test_weak_rvol_still_hard_blocks(tmp_path):
    engine = ActivationEngine(
        _classifier(tmp_path), {}, {}, trading_date_fn=lambda: "2026-09-03"
    )
    res = engine.evaluate(ActivationContext(
        symbol="000370", candidate_type="SWING_BREAKOUT",
        activation_required=("rvol_confirm",), raw_rvol=0.4,
    ))
    assert res.unmet == ("rvol_confirm",)
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.state is ActivationState.ACTIVATION_PENDING


# ── 미분류 candidate_type ──────────────────────────────────────────────────────
def test_blank_candidate_type_normalizes_to_explicit_label():
    assert normalize_candidate_type("") == UNCLASSIFIED_TYPE
    assert normalize_candidate_type("   ") == UNCLASSIFIED_TYPE
    assert normalize_candidate_type(None) == UNCLASSIFIED_TYPE
    assert normalize_candidate_type("SWING_BREAKOUT") == "SWING_BREAKOUT"


def test_unclassified_type_records_with_identity_coefficient(tmp_path):
    c = _classifier(tmp_path)
    assert c.record(2.0, "", "013700", "2026-09-03") is True
    row = json.loads(
        (tmp_path / "rvol_band_log-2026-09-03.jsonl").read_text(encoding="utf-8").splitlines()[0]
    )
    assert row["candidate_type"] == UNCLASSIFIED_TYPE
    assert row["value"] == 2.0  # identity(1.0) 계수 — 날조된 정규화 없음


def test_unclassified_type_classifies_without_error(tmp_path):
    r = _classifier(tmp_path).classify(2.0, "")
    assert r.candidate_type == UNCLASSIFIED_TYPE
    assert r.coefficient == 1.0


# ── pre-entry ABORT 원장 계약 ──────────────────────────────────────────────────
def test_preentry_abort_emits_band_transition_record(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_pullback("2026-09-02T22:00:00+00:00"), now=_NOW)
    rows: list[BandTransitionRecord] = []
    at = _NOW + timedelta(seconds=1)
    trs = store.rewrite_preentry_pass(
        lambda _s: 8000.0, lambda _r, _m: None, now=at,
        transition_sink=rows.extend,
    )
    assert [t.reason for t in trs] == ["price_below_scenario_stop"]
    (row,) = rows
    assert isinstance(row, BandTransitionRecord)
    assert (row.symbol, row.to_state, row.reason) == (
        "000370", "ABORTED", "price_below_scenario_stop",
    )
    assert row.mark == 8000.0
    assert row.stop == 8790.0
    assert row.entry1 == 8980.0
    assert row.archetype == "pullback"
    # 각인된 쿨다운이 원장에도 그대로 실린다(같은 SSOT 재계산).
    assert row.cooldown_until == (at + timedelta(hours=24)).isoformat()
    assert row.invalidation_fired == ()   # 토큰 무효화 경로가 아님(빈 튜플 = 평가했고 발화 0)
    assert row.to_dict()["schema_version"] == "band_transition.v1"


def test_preentry_pass_without_sink_emits_nothing(tmp_path):
    """sink 미주입 = 기존 거동(레코드 생성 0)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_pullback("2026-09-02T22:00:00+00:00"), now=_NOW)
    trs = store.rewrite_preentry_pass(
        lambda _s: 8000.0, lambda _r, _m: None, now=_NOW + timedelta(seconds=1)
    )
    assert len(trs) == 1
