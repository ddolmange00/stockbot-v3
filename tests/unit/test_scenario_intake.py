"""S4-6b ④-1: candidate → 시나리오 큐 좌표 변환 + enqueue→재로드 handoff 테스트."""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.scenario.scenario_intake import candidate_to_scenario, scenarios_from_candidates
from stockbot.scenario.scenario_matcher import build_scenario_match_set
from stockbot.scenario.scenario_queue import Archetype, ScenarioQueueStore, ScenarioState
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence

_PULLBACK_PB = "SWING_PULLBACK_BUY"   # PULLBACK archetype
_BREAKOUT_PB = "SWING_BREAKOUT"               # BREAKOUT archetype
_NOW = datetime(2026, 7, 11, 4, 0, 0, tzinfo=UTC)


def _cand(
    symbol="A",
    *,
    playbooks=(_PULLBACK_PB,),
    entry=100.0,
    stop=90.0,
    target=130.0,
    ladder_leg2=None,
    style="SWING",
    scan_strategy="SCREENER_X",
    entry_strategy="PULLBACK_WAIT",
    gap_reason=None,
    invalidation=(),
    engine_votes=(),
):
    return CandidateItem(
        symbol=symbol,
        rank=1,
        context_score=80.0,
        intraday_potential_score=70.0,
        swing_context_score=80.0,
        candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=tuple(playbooks),
        key_levels=KeyLevels(support=90.0),
        activation_required=(),
        risk_flags=(),
        engine_votes=tuple(engine_votes),
        style=style,
        scenario_entry=entry,
        scenario_stop=stop,
        scenario_target=target,
        scenario_gap_reason=gap_reason,
        ladder_leg2=ladder_leg2,
        scan_strategy=scan_strategy,
        entry_strategy=entry_strategy,
        invalidation=tuple(invalidation),
    )


# ── S4 관측 상시화(B1): intake 요약이 매 스캔 항상 방출 ──────────────────────────
def test_s4_summary_always_emitted_on_clean_scan(caplog):
    """0 skip 인 clean 스캔에서도 요약 방출(적재율 100% 관측 — 구 if-skipped 게이트 폐지)."""
    with caplog.at_level("INFO"):
        recs = scenarios_from_candidates(
            [_cand("A", playbooks=(_PULLBACK_PB,)), _cand("B", playbooks=(_BREAKOUT_PB,))]
        )
    assert len(recs) == 2
    rec = next(r for r in caplog.records if r.msg == "scenario_intake_summary")
    assert rec.converted == 2 and rec.skipped_total == 0
    assert rec.intake_rate == 1.0
    assert rec.skipped_by_reason == {}
    assert rec.intake_by_playbook[_PULLBACK_PB] == {"converted": 1, "skipped": 0}
    assert rec.intake_by_playbook[_BREAKOUT_PB] == {"converted": 1, "skipped": 0}


def test_match_set_intake_carries_all_supported_playbooks_with_stable_ids(caplog):
    evidence = CandidateEvidence(
        candidate_id="scan-1:A",
        scan_run_id="scan-1",
        symbol="A",
        market="KR",
        selection_rank=1,
        display_rank=1,
        origin="UNIVERSE_SCAN",
        pit_cutoff="2026-07-11T00:00:00+00:00",
        feature_revision="git:test",
        bar_revision="krx:A:2026-07-10",
    )
    item = replace(
        _cand("A", playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"), style="SWING"),
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0,
            support_zone_count=2, resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        atr_at_scan=5.0,
        capture_price=100.0,
        candidate_evidence=evidence,
    )
    match_set = build_scenario_match_set(
        item, expires_at="2026-07-12T00:00:00+00:00", strategy_revision="git:test"
    )
    assert match_set is not None
    item = replace(item, scenario_match_set=match_set)

    with caplog.at_level("INFO"):
        records = scenarios_from_candidates([item], trading_date="2026-07-11")

    supported = [outcome for outcome in match_set.outcomes if outcome.status == "SUPPORTED"]
    assert [record.playbook for record in records] == [outcome.playbook for outcome in supported]
    assert [record.scenario_id for record in records] == [outcome.scenario_id for outcome in supported]
    summary = next(record for record in caplog.records if record.msg == "scenario_intake_summary")
    assert summary.candidates == 1
    assert summary.scenario_attempts == 2
    assert summary.converted == 2
    assert summary.skipped_total == 0


def test_scan_intake_persists_new_scenarios_before_retiring_old_hypotheses():
    from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
    from stockbot.shared.contracts.candidate_schema import DataQuality

    calls = []

    class _Store:
        def enqueue(self, record, *, data_quality, now):
            calls.append(("enqueue", record.playbook))
            return record

        def reconcile_candidate_hypotheses(
            self, candidates, *, data_quality, now, retire_unsupported=True
        ):
            calls.append(("reconcile", len(candidates), retire_unsupported))
            return 0

    _enqueue_written_scenarios(
        _Store(), (_cand("A"),), DataQuality(status="OK", provider="fake"),
        scan_profile="intraday", trading_date="2026-07-11",
        now_iso=_NOW.isoformat(), market="KR", scan_mode="INTRADAY",
        file_expires_at="2026-07-12T00:00:00+00:00",
    )

    assert calls[0][0] == "enqueue"
    assert calls[-1][0] == "reconcile"


def _matched_item(
    *, scan_run_id: str, pit_cutoff: str, playbooks: tuple[str, ...]
) -> CandidateItem:
    evidence = CandidateEvidence(
        candidate_id=f"{scan_run_id}:A",
        scan_run_id=scan_run_id,
        symbol="A",
        market="KR",
        selection_rank=1,
        display_rank=1,
        origin="UNIVERSE_SCAN",
        pit_cutoff=pit_cutoff,
        feature_revision="git:test",
        bar_revision=f"krx:A:{pit_cutoff[:10]}",
    )
    item = replace(
        _cand("A", playbooks=playbooks, style="SWING"),
        key_levels=KeyLevels(
            support=90.0,
            support_zone_lo=88.0,
            support_zone_hi=92.0,
            support_zone_count=2,
            resistance=110.0,
            prior_high=120.0,
            prior_low=80.0,
        ),
        atr_at_scan=5.0,
        capture_price=100.0,
        candidate_evidence=evidence,
    )
    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-15T00:00:00+00:00",
        strategy_revision="git:test",
    )
    assert match_set is not None
    return replace(item, scenario_match_set=match_set)


def test_runtime_projection_overlays_each_siblings_durable_rewrite() -> None:
    from stockbot.scenario.scenario_matcher import project_candidate_for_playbook
    from stockbot.scenario.scenario_queue import project_candidate_from_scenario_records

    item = _matched_item(
        scan_run_id="scan-rewrite",
        pit_cutoff="2026-07-11T00:00:00+00:00",
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )
    records = list(scenarios_from_candidates([item], trading_date="2026-07-11"))
    primary = records[0]
    sibling = records[1]
    raised_stop = sibling.stop + (sibling.entry1 - sibling.stop) * 0.25
    rewritten_sibling = replace(sibling, stop=raised_stop)

    runtime_view = project_candidate_from_scenario_records(
        primary, (primary, rewritten_sibling)
    )
    projected = project_candidate_for_playbook(runtime_view, sibling.playbook)
    original_hypothesis = next(
        outcome
        for outcome in item.scenario_match_set.outcomes
        if outcome.playbook == sibling.playbook
    )

    assert projected is not None
    assert projected.scenario_stop == raised_stop
    assert projected.scenario_stop != original_hypothesis.stop


def test_latest_match_set_reconciles_old_playbook_and_stale_replay_cannot_restore_it(
    tmp_path,
):
    from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
    from stockbot.shared.contracts.candidate_schema import DataQuality

    store = ScenarioQueueStore(path=tmp_path / "sq.json")
    quality = DataQuality(status="OK", provider="fake")
    old = _matched_item(
        scan_run_id="scan-old",
        pit_cutoff="2026-07-11T00:00:00+00:00",
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )
    _enqueue_written_scenarios(
        store, (old,), quality,
        scan_profile="close", trading_date="2026-07-11", now_iso=_NOW.isoformat(),
        market="KR", scan_mode="CLOSE", file_expires_at="2026-07-15T00:00:00+00:00",
    )
    assert {r.playbook for r in store.records_watching()} == {
        "SWING_BREAKOUT", "SWING_PULLBACK_BUY"
    }

    fresh = _matched_item(
        scan_run_id="scan-new",
        pit_cutoff="2026-07-11T01:00:00+00:00",
        playbooks=("SWING_PULLBACK_BUY",),
    )
    _enqueue_written_scenarios(
        store, (fresh,), quality,
        scan_profile="close", trading_date="2026-07-11",
        now_iso=(_NOW + timedelta(hours=1)).isoformat(),
        market="KR", scan_mode="CLOSE", file_expires_at="2026-07-15T00:00:00+00:00",
    )
    current = store.records_watching()
    assert [r.playbook for r in current] == ["SWING_PULLBACK_BUY"]
    assert current[0].candidate_view.candidate_evidence.candidate_id == "scan-new:A"

    # A delayed older file may update neither the current row nor a removed sibling.
    _enqueue_written_scenarios(
        store, (old,), quality,
        scan_profile="close", trading_date="2026-07-11",
        now_iso=(_NOW + timedelta(hours=2)).isoformat(),
        market="KR", scan_mode="CLOSE", file_expires_at="2026-07-15T00:00:00+00:00",
    )
    after_replay = store.records_watching()
    assert [r.playbook for r in after_replay] == ["SWING_PULLBACK_BUY"]
    assert after_replay[0].candidate_view.candidate_evidence.candidate_id == "scan-new:A"


def test_boot_read_repairs_hybrid_top_ttl_before_advance_can_expire_fresh_view(tmp_path):
    item = _matched_item(
        scan_run_id="scan-fresh",
        pit_cutoff="2026-07-11T01:00:00+00:00",
        playbooks=("SWING_PULLBACK_BUY",),
    )
    fresh = scenarios_from_candidates([item], trading_date="2026-07-11")[0]
    hybrid = replace(
        fresh,
        scenario_id="scenario-stale-top",
        scenario_revision="scenario.old",
        match_set_id="match-old",
        created_at="2026-07-09T00:00:00+00:00",
        expires_at="2026-07-10T00:00:00+00:00",
        state=ScenarioState.APPROACH,
        last_transition_at="2026-07-09T01:00:00+00:00",
    )
    store = ScenarioQueueStore(path=tmp_path / "sq.json")
    store._write([hybrid], {})

    transitions = store.advance_all(lambda _symbol: None, now=_NOW)

    assert transitions == []
    (repaired,) = store.records_watching()
    hypothesis = item.scenario_match_set.outcomes[0]
    assert repaired.scenario_id == hypothesis.scenario_id
    assert repaired.expires_at == hypothesis.valid_until
    assert repaired.state is ScenarioState.WATCH


def test_s4_intake_by_playbook_breakdown(caplog):
    """playbook별 converted/skipped 적재율 — resolvable-primary skip 은 그 playbook 에 귀속."""
    with caplog.at_level("INFO"):
        scenarios_from_candidates([
            _cand("A", playbooks=(_PULLBACK_PB,)),               # converts
            _cand("B", playbooks=(_PULLBACK_PB,), entry=None),   # skip no_entry, primary=PULLBACK
            _cand("C", playbooks=(_BREAKOUT_PB,)),               # converts
        ])
    rec = next(r for r in caplog.records if r.msg == "scenario_intake_summary")
    assert rec.intake_rate == pytest.approx(2 / 3, abs=1e-4)
    assert rec.skipped_by_reason == {"no_entry_or_stop_coords": 1}
    assert rec.intake_by_playbook[_PULLBACK_PB] == {"converted": 1, "skipped": 1}
    assert rec.intake_by_playbook[_BREAKOUT_PB] == {"converted": 1, "skipped": 0}


def test_s4_empty_candidates_rate_none(caplog):
    with caplog.at_level("INFO"):
        scenarios_from_candidates([])
    rec = next(r for r in caplog.records if r.msg == "scenario_intake_summary")
    assert rec.candidates == 0 and rec.converted == 0 and rec.intake_rate is None


# ── W7 item3: re-intake 컨텍스트 로그 분리(durable 퍼널 미오염) ──────────────────
def test_reintake_source_emits_debug_summary_not_info(caplog):
    """source='reintake' → scenario_reintake_summary(debug), scenario_intake_summary(info) 미방출 —
    5분 cadence 재집계 재방출이 durable 퍼널 소비자(scan info)를 오염시키지 않는다."""
    with caplog.at_level("DEBUG"):
        scenarios_from_candidates([_cand("A")], trading_date="2026-07-11", source="reintake")
    msgs = {r.msg for r in caplog.records}
    assert "scenario_reintake_summary" in msgs
    assert "scenario_intake_summary" not in msgs


def test_scan_source_default_emits_info_summary(caplog):
    """기본 source='scan' 은 종전대로 scenario_intake_summary(info) 방출(byte-identical 하위호환)."""
    with caplog.at_level("DEBUG"):
        scenarios_from_candidates([_cand("A")], trading_date="2026-07-11")
    msgs = {r.msg for r in caplog.records}
    assert "scenario_intake_summary" in msgs
    assert "scenario_reintake_summary" not in msgs


def test_reintake_source_never_writes_durable_summary(tmp_path):
    """검수 fix3(구조 가드): source='reintake' + observe_dir 동시 주입이어도 durable 스캔 퍼널 JSON 은
    미기록 — 미래 호출자가 재집계로 scan 퍼널을 덮지 못한다(docstring 계약을 구조로 강제)."""
    from stockbot.shared.paths import intake_summary_path

    scenarios_from_candidates(
        [_cand("A")], trading_date="2026-07-11", observe_dir=tmp_path, source="reintake"
    )
    assert not intake_summary_path(tmp_path).exists()


# ── W2-S3(A-1): entry2 채택 소스 provenance 집계(structure vs range_frac 채택 비율 측정 훅) ──────
def test_s4_entry2_by_source_distribution(caplog):
    """적재된 entry2 소스를 summary 가 집계 — 구조 leg2 채택(structure) vs 동적 range 분할(range_frac).
    A-1 '채택 비율 미측정' 해소(shadow 가동 시 자동 축적)."""
    with caplog.at_level("INFO"):
        scenarios_from_candidates([
            _cand("A", ladder_leg2=93.0),   # 구조 leg2 in-range → structure
            _cand("B", ladder_leg2=105.0),  # range 밖 → range_frac 동적 분할
            _cand("C", ladder_leg2=None),   # 구조 부재 → range_frac
        ])
    rec = next(r for r in caplog.records if r.msg == "scenario_intake_summary")
    assert rec.entry2_by_source == {"structure": 1, "range_frac": 2}


# ── W6-S4: 전환 요약 durable JSON write(surface_export → 대시보드 전환 퍼널) ─────────────────
def test_w6s4_durable_summary_written_roundtrip(tmp_path):
    """observe_dir 주입 시 전환 요약이 durable JSON 으로 영속되고, surface_export 리더가 되읽는다."""
    from stockbot.scenario.scenario_intake import SCENARIO_INTAKE_SUMMARY_SCHEMA
    from stockbot.shared.paths import intake_summary_path
    from stockbot.shared.utils.atomic_json import read_json_or_none
    from stockbot.surface.surface_export import build_intake_funnel_section

    scenarios_from_candidates(
        [
            _cand("A", playbooks=(_PULLBACK_PB,)),               # converts
            _cand("B", playbooks=(_PULLBACK_PB,), entry=None),   # skip no_entry
            _cand("C", playbooks=(_BREAKOUT_PB,)),               # converts
        ],
        trading_date="2026-07-11",
        observe_dir=tmp_path,
    )
    doc = read_json_or_none(intake_summary_path(tmp_path))
    assert doc is not None
    assert doc["schema_version"] == SCENARIO_INTAKE_SUMMARY_SCHEMA
    assert doc["candidates"] == 3 and doc["converted"] == 2
    assert doc["skipped_by_reason"] == {"no_entry_or_stop_coords": 1}
    assert doc["trading_date"] == "2026-07-11"
    # surface 리더가 이 durable 요약을 그대로 되읽어 섹션 투영(재계산 0).
    section = build_intake_funnel_section(doc, now=_NOW)
    assert section["candidates"] == 3 and section["converted"] == 2
    assert section["skipped_by_reason"] == {"no_entry_or_stop_coords": 1}
    assert section["error"] is None


def test_w6s4_no_durable_write_without_observe_dir(tmp_path):
    """observe_dir 미주입(기존 호출부·테스트) = 로그만·durable 파일 미생성(byte-identical)."""
    from stockbot.shared.paths import intake_summary_path

    scenarios_from_candidates([_cand("A")], trading_date="2026-07-11")
    assert not intake_summary_path(tmp_path).exists()


def test_w6s4_durable_write_failsoft(tmp_path, caplog):
    """durable write 실패(디스크 오류)가 스캔/큐 적재를 절대 차단하지 않는다 — 삼키고 로그만."""
    # observe_dir 를 파일로 만들어 그 하위 write 를 강제 실패(디렉토리 대신 파일 → OSError).
    bad = tmp_path / "not_a_dir"
    bad.write_text("x")
    with caplog.at_level("WARNING"):
        recs = scenarios_from_candidates(
            [_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,))],
            trading_date="2026-07-11",
            observe_dir=bad,
        )
    # 변환 결과는 정상 반환(write 실패와 무관 — fail-soft).
    assert sorted(r.symbol for r in recs) == ["A", "B"]
    assert any(r.msg == "scenario_intake_summary_write_failed" for r in caplog.records)


# ── 변환: happy path ────────────────────────────────────────────────────────────
def test_pullback_full_scenario():
    rec = candidate_to_scenario(_cand(), scan_profile="premarket_daily", trading_date="2026-07-11")
    assert rec is not None
    assert rec.symbol == "A"
    assert rec.playbook == _PULLBACK_PB
    assert rec.archetype is Archetype.PULLBACK
    assert rec.entry1 == 100.0
    assert rec.stop == 90.0
    assert rec.target == 130.0
    assert rec.entry2 == 95.0            # 구조 leg2 부재 → range (90,100) 중앙 동적 배치(휩쏘 방지)
    assert rec.style == "SWING"          # STR-3 이후 등록 셋업의 지평은 SWING 단일
    assert rec.scan_strategy == "SCREENER_X"
    assert rec.entry_strategy == "PULLBACK_WAIT"
    assert rec.scan_profile == "premarket_daily"
    assert rec.trading_date == "2026-07-11"
    assert rec.state is ScenarioState.WATCH  # 수명 필드는 enqueue 가 채움(변환 시점은 default)


def test_breakout_archetype():
    rec = candidate_to_scenario(_cand(playbooks=(_BREAKOUT_PB,)))
    assert rec is not None
    assert rec.archetype is Archetype.BREAKOUT


def test_structural_leg2_within_band_preferred():
    # 구조 leg2 가 (stop, entry1) 안이면 그대로 채택(동적 프랙션 95 아닌 구조값 93). 돌파 등 정상 경로 유지.
    rec = candidate_to_scenario(_cand(entry=100.0, stop=90.0, ladder_leg2=93.0))
    assert rec is not None
    assert rec.entry2 == 93.0            # stop(90) < 93 < entry1(100) → 구조 우선(중앙 95 아님)


def test_leg2_outside_band_falls_back_to_dynamic_within_range():
    # 대표님 2026-07-15: 구조 leg2 가 range 밖이어도 2차는 유효구간 안에 동적 배치(드롭 아님).
    # leg2 >= entry1(얕음) → range 중앙(95)로
    assert candidate_to_scenario(_cand(ladder_leg2=105.0)).entry2 == 95.0
    # leg2 <= stop(너무 깊음 — 눌림/리버설 구조가 손절 아래로 밀린 케이스) → range 중앙(95)로
    assert candidate_to_scenario(_cand(ladder_leg2=88.0)).entry2 == 95.0
    # 구조 leg2 부재도 동일
    assert candidate_to_scenario(_cand(ladder_leg2=None)).entry2 == 95.0


def test_invalidation_comes_from_the_setup_not_the_candidate_field():
    """W2-4(2026-09-05): 무효화 조건은 **부착된 셋업**의 선언이다.

    구 계약은 후보 필드를 그대로 복사했다 — 그래서 어제 파일의 낡은 어휘가 오늘 큐로 그대로
    들어왔고(그 토큰들은 이제 어느 셋업도 선언하지 않아 flat 레벨을 다시 보게 된다), 후보 경로와
    시나리오 경로가 각자 다른 표를 볼 여지가 있었다. 이제 둘 다 레지스트리 한 표를 본다.
    """
    from stockbot.strategies.strategy_spec import derive_setup_invalidation

    rec = candidate_to_scenario(_cand(invalidation=("gap_down", "vwap_lost")))
    assert rec.invalidation == derive_setup_invalidation()[_PULLBACK_PB]
    assert "gap_down" not in rec.invalidation


# ── 변환: honest-skip 분기 ──────────────────────────────────────────────────────
def test_no_playbook_skips():
    assert candidate_to_scenario(_cand(playbooks=())) is None


def test_unknown_playbook_skips():
    assert candidate_to_scenario(_cand(playbooks=("NOT_A_REGISTERED_PB",))) is None


def test_missing_scenario_entry_skips():
    assert candidate_to_scenario(_cand(entry=None)) is None


def test_missing_scenario_stop_skips():
    assert candidate_to_scenario(_cand(stop=None)) is None


@pytest.mark.parametrize("bad", [0.0, -5.0, float("nan"), float("inf")])
def test_nonfinite_entry_skips(bad):
    assert candidate_to_scenario(_cand(entry=bad)) is None


def test_degenerate_geometry_stop_above_entry_skips():
    # stop >= entry1 → ScenarioRecordError → honest-skip(스캔 abort 아님)
    assert candidate_to_scenario(_cand(entry=100.0, stop=110.0)) is None


def test_rr_below_floor_skips_despite_valid_coords():
    # W2-S2: gross RR<1 기하 결격 후보(좌표는 유효)는 큐 미적재(honest-skip). 좌표 부재 스킵과 다름.
    assert candidate_to_scenario(
        _cand(entry=100.0, stop=90.0, target=105.0, gap_reason="rr_below_floor")) is None


def test_rr_below_floor_aggregated_in_summary(caplog):
    # W2-S2: rr_below_floor 결격이 skipped_by_reason 로 집계(관측 커버·검열 방지). primary 에도 귀속.
    with caplog.at_level("INFO"):
        scenarios_from_candidates([
            _cand("A", playbooks=(_PULLBACK_PB,)),                                   # converts
            _cand("B", playbooks=(_PULLBACK_PB,), gap_reason="rr_below_floor"),      # skip rr floor
        ])
    rec = next(r for r in caplog.records if r.msg == "scenario_intake_summary")
    assert rec.converted == 1 and rec.skipped_total == 1
    assert rec.skipped_by_reason == {"rr_below_floor": 1}
    assert rec.intake_by_playbook[_PULLBACK_PB] == {"converted": 1, "skipped": 1}


def test_other_gap_reasons_do_not_skip():
    # W2-S2 경계: trail_mode 등 타 gap_reason(진입/스톱 좌표 유효)는 skip 아님 — rr_below_floor 만
    # 결격 강등. trail_mode 는 target None(신고가 트레일)이라 target=None 으로 realistic 하게.
    rec = candidate_to_scenario(_cand(target=None, gap_reason="trail_mode"))
    assert rec is not None
    assert rec.scenario_gap_reason == "trail_mode"


def test_record_style_is_setup_horizon_not_candidate_style():
    """W2-3(2026-09-05): 레코드 ``style`` = **셋업 지평**(primary playbook 의 ``resolve_horizon``)이다.

    구 계약은 후보 ``style`` 을 그대로 복사하고 STYLES 밖이면 None 으로 떨궜다 — 후보 union 값이
    TTL·쿨다운을 정하는 구조라 셋업 지평과 어긋났다. 이제 후보가 어떤 style 을 들고 오든(어휘 밖
    값 포함) 레코드 지평은 셋업이 정한다(STR-3 이후 등록 셋업은 전부 SWING 지평).
    """
    rec = candidate_to_scenario(_cand(style="WEEKLY"))  # STYLES 밖 — 무시된다
    assert rec is not None
    assert rec.playbook == _PULLBACK_PB == "SWING_PULLBACK_BUY"
    assert rec.style == "SWING"        # 셋업 지평
    assert rec.sleeve == "SWING"       # 슬리브도 같은 축에서 파생
    # 후보 union style 이 지평을 흔들지 못한다 — 같은 셋업이면 값이 같다.
    assert candidate_to_scenario(_cand(style="SWING")).style == "SWING"


def test_record_style_swing_setup_stays_swing():
    rec = candidate_to_scenario(_cand(playbooks=("SWING_PULLBACK_BUY",), style="SWING"))
    assert rec is not None and rec.style == "SWING" and rec.sleeve == "SWING"


def test_target_none_when_absent():
    rec = candidate_to_scenario(_cand(target=None))
    assert rec is not None
    assert rec.target is None


# ── scenarios_from_candidates: 유효만 통과 ──────────────────────────────────────
def test_scenarios_from_candidates_drops_unconvertible():
    items = [
        _cand("A"),                       # ok
        _cand("B", playbooks=()),         # skip(no pb)
        _cand("C", entry=None),           # skip(no coord)
        _cand("D", playbooks=(_BREAKOUT_PB,)),  # ok
    ]
    recs = scenarios_from_candidates(items, trading_date="2026-07-11")
    assert [r.symbol for r in recs] == ["A", "D"]


# ── enqueue → 재로드 handoff (스캔 producer → 트레이더 큐 재로드) ────────────────
def test_enqueue_then_queue_reload_roundtrip(tmp_path):
    store = ScenarioQueueStore(path=tmp_path / "scenario_queue.json")
    recs = scenarios_from_candidates([_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,))])
    for rec in recs:
        assert store.enqueue(rec, now=_NOW) is not None
    # 별도(트레이더) 재로드: 새 store 인스턴스가 디스크에서 감시 대상 재수화.
    reloaded = ScenarioQueueStore(path=tmp_path / "scenario_queue.json")
    watching = reloaded.records_watching()
    assert sorted(r.symbol for r in watching) == ["A", "B"]
    assert all(r.state is ScenarioState.WATCH for r in watching)


def test_enqueue_is_orderless_no_fire(tmp_path):
    # R4: enqueue 후 어떤 leg 도 체결 마커가 없다(주문 0).
    store = ScenarioQueueStore(path=tmp_path / "q.json")
    rec = candidate_to_scenario(_cand("A"))
    enq = store.enqueue(rec, now=_NOW)
    assert enq.fired_legs == ()
    assert enq.state is ScenarioState.WATCH


# ── orchestrator 헬퍼: now_iso 파싱·fail-soft ────────────────────────────────────
def test_orchestrator_enqueue_helper_wires_queue(tmp_path):
    from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
    from stockbot.shared.contracts.candidate_schema import DataQuality

    store = ScenarioQueueStore(path=tmp_path / "sq.json")
    _enqueue_written_scenarios(
        store,
        (_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,)), _cand("C", playbooks=())),
        DataQuality(status="OK", provider="fake"),
        scan_profile="premarket_daily",
        trading_date="2026-07-11",
        now_iso=_NOW.isoformat(),
        market="KR",
        scan_mode="CLOSE",
        file_expires_at="2999-01-01T00:00:00+00:00",
    )
    assert sorted(r.symbol for r in store.records_watching()) == ["A", "B"]  # C skipped


def test_orchestrator_enqueue_data_gate_reject(tmp_path):
    # C7/C8: STALE data_quality → enqueue 가 거부(큐 비어 있음).
    from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
    from stockbot.shared.contracts.candidate_schema import DataQuality

    store = ScenarioQueueStore(path=tmp_path / "sq.json")
    _enqueue_written_scenarios(
        store,
        (_cand("A"),),
        DataQuality(status="STALE", provider="fake"),
        scan_profile=None,
        trading_date="2026-07-11",
        now_iso=_NOW.isoformat(),
        market="KR",
        scan_mode="CLOSE",
        file_expires_at="2999-01-01T00:00:00+00:00",
    )
    assert store.records_watching() == []


def test_orchestrator_enqueue_bad_now_iso_is_noop(tmp_path):
    from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
    from stockbot.shared.contracts.candidate_schema import DataQuality

    store = ScenarioQueueStore(path=tmp_path / "sq.json")
    _enqueue_written_scenarios(
        store, (_cand("A"),), DataQuality(status="OK", provider="fake"),
        scan_profile=None, trading_date=None, now_iso="not-a-timestamp",
        market="KR", scan_mode="CLOSE", file_expires_at="2999-01-01T00:00:00+00:00",
    )
    assert store.records_watching() == []  # 파싱 실패 → 적재 생략(fail-soft)


# ── W7-1a: origin (lane 축) 스탬프 ────────────────────────────────────────────────
def test_origin_scan_by_default():
    """워치리스트 seed 태그 없는 후보 = origin "scan"."""
    rec = candidate_to_scenario(_cand("A"))
    assert rec.origin == "scan"


def test_origin_watchlist_when_seed_tagged():
    """engine_votes 에 WATCHLIST_SEED_TAG 가 실린 후보 = origin "watchlist"."""
    from stockbot.scenario.watchlist import WATCHLIST_SEED_TAG

    rec = candidate_to_scenario(_cand("A", engine_votes=(WATCHLIST_SEED_TAG,)))
    assert rec.origin == "watchlist"


# ── W7-1a: re-intake 패스 ─────────────────────────────────────────────────────────
def _file_dict(items, *, status="OK", expires_at="2999-01-01T00:00:00+00:00",
               trading_date="2026-07-17", scan_profile="premarket_daily"):
    """parse_candidate_file 로 되읽히는 raw candidate 파일 dict(round-trip)."""
    from stockbot.shared.contracts.candidate_schema import (
        SCHEMA_VERSION,
        CandidateFile,
        DataQuality,
    )

    cf = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market="KR",
        scan_mode="PREMARKET",
        created_at_utc="2026-07-17T00:00:00+00:00",
        expires_at=expires_at,
        data_quality=DataQuality(status=status, provider="fake"),
        candidates=tuple(items),
        scan_profile=scan_profile,
    )
    return cf.to_dict()


def test_reintake_from_file_enqueues_new(tmp_path):
    from stockbot.scenario.scenario_intake import reintake_from_candidate_file

    store = ScenarioQueueStore(path=tmp_path / "q.json")
    raw = _file_dict([_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,)), _cand("C", playbooks=())])
    summary = reintake_from_candidate_file(raw, store, now=_NOW)
    assert summary["attempted"] == 2  # C skipped (no playbook)
    assert summary["enqueued_new"] == 2
    assert summary["updated"] == 0
    assert sorted(r.symbol for r in store.records_watching()) == ["A", "B"]


def test_reintake_is_idempotent_second_pass_zero_new(tmp_path):
    """③ 같은 파일 2회 → 2회차 신규 0(멱등)·전부 updated."""
    from stockbot.scenario.scenario_intake import reintake_from_candidate_file

    store = ScenarioQueueStore(path=tmp_path / "q.json")
    raw = _file_dict([_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,))])
    first = reintake_from_candidate_file(raw, store, now=_NOW)
    assert first["enqueued_new"] == 2
    second = reintake_from_candidate_file(raw, store, now=_NOW)
    assert second["enqueued_new"] == 0
    assert second["updated"] == 2
    assert len(store.records_watching()) == 2  # 중복 적재 없음


def test_reintake_preserves_plan_sizing_on_preposition_refresh(tmp_path):
    """5분 re-intake도 scan과 같은 sizing context로 plan_*를 null 덮어쓰지 않는다."""
    from stockbot.scenario.scenario_intake import reintake_from_candidate_file

    store = ScenarioQueueStore(path=tmp_path / "q.json")
    raw = _file_dict([_cand("A", ladder_leg2=95.0)])
    sizing = {"risk_budget_krw": 50_000.0, "account_equity": 10_000_000.0}

    reintake_from_candidate_file(raw, store, now=_NOW, **sizing)
    first = store.records_watching()[0]
    assert first.plan_qty_leg1 is not None and first.plan_risk_krw is not None

    reintake_from_candidate_file(raw, store, now=_NOW, **sizing)
    refreshed = store.records_watching()[0]
    assert refreshed.plan_qty_leg1 == first.plan_qty_leg1
    assert refreshed.plan_qty_leg2 == first.plan_qty_leg2
    assert refreshed.plan_risk_krw == first.plan_risk_krw


def test_production_reintake_requires_sizing_context():
    """최신 파일 production API는 sizing 누락 호출 자체를 허용하지 않는다."""
    import inspect

    from stockbot.scenario.scenario_intake import reintake_latest_candidate_file

    params = inspect.signature(reintake_latest_candidate_file).parameters
    assert params["risk_budget_krw"].default is inspect.Parameter.empty
    assert params["account_equity"].default is inspect.Parameter.empty


def test_reintake_cooldown_symbol_refused_then_readmitted(tmp_path):
    """④ 쿨다운 심볼 재적재 거부 → 쿨다운 만료 후 재적재 성공."""
    from datetime import timedelta

    from stockbot.scenario.scenario_intake import reintake_from_candidate_file

    store = ScenarioQueueStore(
        path=tmp_path / "q.json", cooldown_hours=24.0,
    )
    # A 를 적재 → abort_preentry 로 쿨다운 등록(ABORTED = terminal + 쿨다운).
    enq = store.enqueue(candidate_to_scenario(_cand("A")), data_quality="OK", now=_NOW)
    assert store.abort_preentry(enq.scenario_id, now=_NOW) is not None
    assert store.cooldowns(now=_NOW)  # 쿨다운 활성

    raw = _file_dict([_cand("A")])
    blocked = reintake_from_candidate_file(raw, store, now=_NOW)
    assert blocked["enqueued_new"] == 0
    assert blocked["skipped_by_reason"].get("cooldown") == 1
    assert store.records_watching() == []

    later = _NOW + timedelta(hours=25)  # 쿨다운(24h) 만료
    readmit = reintake_from_candidate_file(raw, store, now=later)
    assert readmit["enqueued_new"] == 1
    assert [r.symbol for r in store.records_watching()] == ["A"]


def test_reintake_data_gate_reject_attributed(tmp_path):
    """data_quality STALE 파일 = 전 후보 enqueue 거부, skipped_by_reason=data_quality."""
    from stockbot.scenario.scenario_intake import reintake_from_candidate_file

    store = ScenarioQueueStore(path=tmp_path / "q.json")
    raw = _file_dict([_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,))], status="STALE")
    summary = reintake_from_candidate_file(raw, store, now=_NOW)
    assert summary["enqueued_new"] == 0
    assert summary["skipped_by_reason"].get("data_quality") == 2
    assert store.records_watching() == []


# ── W7-1a: reintake_latest_candidate_file (파일 선택 + fail-soft) ─────────────────
def test_reintake_latest_selects_newest_by_mtime(tmp_path):
    """⑤ 당일 KR_*_<date>.json 중 mtime 최신 1개 선택 → re-intake."""
    import os

    from stockbot.scenario.scenario_intake import reintake_latest_candidate_file
    from stockbot.shared.paths import candidates_dir
    from stockbot.shared.utils.atomic_json import write_json

    cdir = candidates_dir(tmp_path)
    cdir.mkdir(parents=True, exist_ok=True)
    # 오래된 파일(심볼 OLD) + 최신 파일(심볼 A/B). 최신만 재적재되어야.
    write_json(cdir / "KR_PREMARKET_2026-07-17.json", _file_dict([_cand("OLD")]))
    write_json(cdir / "KR_CLOSE_2026-07-17.json",
               _file_dict([_cand("A"), _cand("B", playbooks=(_BREAKOUT_PB,))]))
    # mtime 순서 강제(CLOSE 를 더 최신으로).
    old_t = _NOW.timestamp()
    os.utime(cdir / "KR_PREMARKET_2026-07-17.json", (old_t, old_t))
    os.utime(cdir / "KR_CLOSE_2026-07-17.json", (old_t + 100, old_t + 100))

    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    summary = reintake_latest_candidate_file(
        store, now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
        risk_budget_krw=50_000.0, account_equity=10_000_000.0,
    )
    assert summary["file"] == "KR_CLOSE_2026-07-17.json"
    assert sorted(r.symbol for r in store.records_watching()) == ["A", "B"]


def test_reintake_latest_no_file_is_noop(tmp_path):
    """⑤ 당일 후보 파일 부재 = no-op(fail-soft·주문 0)."""
    from stockbot.scenario.scenario_intake import reintake_latest_candidate_file

    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    summary = reintake_latest_candidate_file(
        store, now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
        risk_budget_krw=50_000.0, account_equity=10_000_000.0,
    )
    assert summary["file"] is None
    assert summary["attempted"] == 0
    assert summary["noop_reason"] == "no_candidate_file"
    assert store.records_watching() == []


def test_reintake_latest_corrupt_file_is_noop(tmp_path):
    """⑤ 손상 후보 파일(비-JSON/스키마 위반) = no-op(fail-soft — 예외 삼킴)."""
    from stockbot.scenario.scenario_intake import reintake_latest_candidate_file
    from stockbot.shared.paths import candidates_dir

    cdir = candidates_dir(tmp_path)
    cdir.mkdir(parents=True, exist_ok=True)
    (cdir / "KR_CLOSE_2026-07-17.json").write_text("{ this is not valid json ")

    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    summary = reintake_latest_candidate_file(
        store, now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
        risk_budget_krw=50_000.0, account_equity=10_000_000.0,
    )
    assert summary["attempted"] == 0
    assert summary["noop_reason"] in ("unreadable_file", "schema_violation")
    assert store.records_watching() == []


# ── S9-b: 역행 강도 태그가 시나리오 큐까지 흐르는가(근거 채널 재사용·좌표/사이징 불변) ────────────
def _plan_fields(rec):
    """시나리오 좌표 + worst-case 사이징 전수(태그 부착이 여기 닿으면 안 된다)."""
    return (
        rec.entry1, rec.entry1_best, rec.entry2, rec.entry2_best, rec.stop, rec.target,
        rec.zone_lo, rec.zone_hi, rec.plan_qty_leg1, rec.plan_qty_leg2, rec.plan_risk_krw,
        rec.playbook, rec.archetype, rec.style, rec.scan_strategy, rec.entry_strategy,
        rec.scenario_gap_reason, rec.invalidation,
    )


def test_counter_trend_tag_rides_scenario_queue_via_existing_candidate_view():
    """근거 채널은 **기존** ``candidate_view.engine_votes`` 다 — 새 필드 0.

    시나리오 큐 레코드가 후보 스냅샷을 통째로 임베드하므로(F1 과도기 운반체) 태그는 별도 배선
    없이 큐·재로드까지 그대로 실린다. 이것이 승인 계층이 읽는 계보의 근거 축이다.
    """
    from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER

    rec = candidate_to_scenario(
        _cand("A", engine_votes=("VCP_DETECTED", TAG_COUNTER_TREND_LEADER))
    )
    assert rec is not None
    assert TAG_COUNTER_TREND_LEADER in rec.candidate_view.engine_votes
    # to_dict/from_dict 왕복(영속 경계)에서도 보존.
    restored = type(rec).from_dict(rec.to_dict())
    assert TAG_COUNTER_TREND_LEADER in restored.candidate_view.engine_votes


def test_counter_trend_tag_does_not_change_scenario_coordinates_or_sizing():
    """뮤테이션 락: 태그 부착 전후 좌표·plan_qty·plan_risk 가 전부 동일(가중 0)."""
    from stockbot.strategies.signals.enrich.momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
    )

    base_votes = ("VCP_DETECTED",)
    base = candidate_to_scenario(
        _cand("A", engine_votes=base_votes),
        risk_budget_krw=200_000.0, account_equity=10_000_000.0,
    )
    assert base is not None and base.plan_qty_leg1 is not None
    for tag in (TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD):
        tagged = candidate_to_scenario(
            _cand("A", engine_votes=(*base_votes, tag)),
            risk_budget_krw=200_000.0, account_equity=10_000_000.0,
        )
        assert tagged is not None
        assert _plan_fields(tagged) == _plan_fields(base), tag
        # 유일한 diff = 후보 스냅샷 votes 에 태그 1개.
        assert tuple(
            v for v in tagged.candidate_view.engine_votes if v != tag
        ) == tuple(base.candidate_view.engine_votes)


def test_counter_trend_evidence_string_matches_the_scenario_entry_label():
    """근거 문자열 계층(matrix)과 시나리오의 2차 라벨이 같은 어휘로 만난다 — 라우팅은 여전히 0."""
    from stockbot.strategies.matrix import LEADERSHIP_EVIDENCE, leadership_evidence
    from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER

    rec = candidate_to_scenario(
        _cand("A", entry_strategy="SUPPORT_WAIT",
              engine_votes=("VCP_DETECTED", TAG_COUNTER_TREND_LEADER))
    )
    assert rec is not None and rec.entry_strategy == "SUPPORT_WAIT"
    assert leadership_evidence(
        rec.candidate_view.engine_votes, entry_strategy=rec.entry_strategy
    ) == (LEADERSHIP_EVIDENCE[TAG_COUNTER_TREND_LEADER].line(),)


def test_rescue_skips_a_setup_the_match_set_already_rejected() -> None:
    """2026-09-08 22:0x crash-loop 발원지: REJECTED 셋업을 rescue 가 재적재 → 루프 projection 불가."""
    from types import SimpleNamespace

    from stockbot.scenario.scenario_intake import _match_set_rejects
    def _cand(outcomes):
        ms = None if outcomes is None else SimpleNamespace(outcomes=[
            SimpleNamespace(playbook=pb, status=SimpleNamespace(value=st)) for pb, st in outcomes])
        return SimpleNamespace(symbol="388210", scenario_match_set=ms)
    assert _match_set_rejects(_cand([("SWING_BREAKOUT", "REJECTED")]), "SWING_BREAKOUT") is True
    assert _match_set_rejects(_cand([("SWING_BREAKOUT", "SUPPORTED")]), "SWING_BREAKOUT") is False
    # match-set 이 없거나 그 playbook 의 outcome 이 없는 후보 = 진짜 '시나리오 없음' → rescue 대상 유지
    assert _match_set_rejects(_cand(None), "SWING_BREAKOUT") is False
    # 다른 셋업의 REJECTED 는 이 셋업을 막지 않는다(판정은 playbook 단위).
    assert _match_set_rejects(
        _cand([("EVENT_CONTINUATION", "REJECTED")]), "SWING_BREAKOUT"
    ) is False


def test_update_only_slot_does_not_retire_a_hypothesis_missing_from_its_file(tmp_path):
    """STR-13: 장중 갱신 슬롯은 큐를 **갱신만** 한다(제거 축 off).

    장중 후보 파일은 그날 가설의 전수 재진술이 아니다 — 07:00 에 적재된 playbook 이 10:00 파일의
    match set 에 없다는 이유로 은퇴시키면 감시 슬롯이 감시 대상을 지운다.
    """
    from stockbot.app.scan.scan_orchestrator import _enqueue_written_scenarios
    from stockbot.shared.contracts.candidate_schema import DataQuality

    store = ScenarioQueueStore(path=tmp_path / "sq.json")
    quality = DataQuality(status="OK", provider="fake")
    premarket = _matched_item(
        scan_run_id="scan-0700",
        pit_cutoff="2026-07-11T00:00:00+00:00",
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )
    _enqueue_written_scenarios(
        store, (premarket,), quality,
        scan_profile="premarket", trading_date="2026-07-11", now_iso=_NOW.isoformat(),
        market="KR", scan_mode="PREMARKET", file_expires_at="2026-07-15T00:00:00+00:00",
    )
    assert {r.playbook for r in store.records_watching()} == {
        "SWING_BREAKOUT", "SWING_PULLBACK_BUY"
    }

    intraday = _matched_item(
        scan_run_id="scan-1000",
        pit_cutoff="2026-07-11T01:00:00+00:00",
        playbooks=("SWING_PULLBACK_BUY",),
    )
    _enqueue_written_scenarios(
        store, (intraday,), quality,
        scan_profile="intraday", trading_date="2026-07-11",
        now_iso=(_NOW + timedelta(hours=1)).isoformat(),
        market="KR", scan_mode="INTRADAY_UPDATE",
        file_expires_at="2026-07-15T00:00:00+00:00",
        update_only=True,
    )
    assert {r.playbook for r in store.records_watching()} == {
        "SWING_BREAKOUT", "SWING_PULLBACK_BUY"
    }
