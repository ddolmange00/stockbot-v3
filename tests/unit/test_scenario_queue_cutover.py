"""Scenario-queue candidate view (S4-6c1): the candidate-file round-trip and scenario-less exclusion."""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

from stockbot.scenario.scenario_intake import scenarios_from_candidates
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
    parse_candidate_file,
)

_SYM = "000660"
_EXPIRES = "2999-01-01T00:00:00+00:00"
_NOW = datetime(2026, 5, 29, 4, 0, 0, tzinfo=UTC)


def _holding_candidate(symbol: str = _SYM) -> CandidateItem:
    """A schema-valid, scenario-HOLDING SWING_BREAKOUT candidate: orb_high (72000) below the live
    price (72600) fires the watcher IMMEDIATE, and the scenario_* coords make it queue-eligible."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        # STR-3: 돌파 트리거는 S04 trigger_chain 2순위(prior_high). ``resistance`` 는 그 셋업의
        # stop_source 라 값이 있으면 사이저가 구조 스톱으로 전환돼 스톱 기하가 갈린다.
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _old_path_item(item: CandidateItem) -> CandidateItem:
    """Reconstruct the FILE path's CandidateItem: parse_candidate_file (the loader's C3) + the C1
    per-item expiry stamp (``replace(c, expires_at=cf.expires_at)``) — exactly what candidate_loader
    produced before the cutover, minus the deleted module."""
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date="2026-05-29", market="KR",
        scan_mode="INTRADAY", created_at_utc="2026-05-29T00:00:00+00:00",
        expires_at=_EXPIRES, data_quality=DataQuality(status="OK", provider="test"),
        candidates=(item,),
    )
    parsed = parse_candidate_file(cf.to_dict())
    return replace(parsed.candidates[0], expires_at=parsed.expires_at)


def _new_path_item(item: CandidateItem, tmp_path) -> CandidateItem:
    """The QUEUE path's CandidateItem: intake stamps the file expiry (as _enqueue_written_scenarios
    does), embeds candidate_view, enqueues, and a SEPARATE store instance rehydrates off disk — the
    real crash-reload path the trader loop uses."""
    stamped = replace(item, expires_at=_EXPIRES)
    recs = scenarios_from_candidates([stamped])
    assert len(recs) == 1
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(recs[0], now=_NOW)
    reloaded = ScenarioQueueStore(tmp_path / "scenario_queue.json")  # fresh = disk rehydrate
    active = reloaded.active_records()
    assert len(active) == 1
    return active[0].to_candidate_view()


# ── 1. CandidateItem 동등성 (실직렬화 왕복) ──────────────────────────────────────
def test_candidate_view_roundtrip_equals_file_path(tmp_path):
    item = _holding_candidate()
    old = _old_path_item(item)
    new = _new_path_item(item, tmp_path)
    assert new == old                          # dataclass 동등(전 필드)
    assert new.to_dict() == old.to_dict()      # 직렬화 표면도 동일(필드 드리프트 0)
    assert new.expires_at == _EXPIRES          # per-tick 만료 좌표가 큐 경로에서도 보존(게이트 충실도)


# ── 3. F2 자격 정책 pin (scenario-less = 큐 미적재 = 진입 제외) ────────────────────
def _scenario_less_candidate(symbol: str = "005930") -> CandidateItem:
    """진입 좌표(scenario_*)·playbook 없는 후보 — 파일 경로엔 실렸으나 큐엔 미적재(honest-skip)."""
    return CandidateItem(
        symbol=symbol, rank=2, context_score=50.0, intraday_potential_score=40.0,
        swing_context_score=40.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def test_scenario_less_candidate_excluded_from_queue(tmp_path, caplog):
    holding = _holding_candidate("000660")
    scenario_less = _scenario_less_candidate("005930")
    with caplog.at_level("INFO"):
        recs = scenarios_from_candidates([holding, scenario_less])
    # 의도된 자격 정책: 시나리오-보유만 큐에 (scenario-less 는 진입 대상 제외).
    assert [r.symbol for r in recs] == ["000660"]
    # skip 관측 등재(S4 상시 요약): intake 요약이 구조화 로그로 스탬프된다.
    skip_recs = [r for r in caplog.records if r.msg == "scenario_intake_summary"]
    assert len(skip_recs) == 1
    assert skip_recs[0].skipped_total == 1
    assert skip_recs[0].converted == 1
    assert skip_recs[0].intake_rate == 0.5   # 2 후보 중 1 적재
    assert skip_recs[0].skipped_by_reason == {"no_primary_playbook": 1}

    # 큐 reload 는 홀딩 후보만 노출한다(파일 경로였다면 scenario-less 도 tick 에 흘렀을 것 — pin).
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    for rec in recs:
        store.enqueue(rec, now=_NOW)
    reloaded = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    assert [r.symbol for r in reloaded.active_records()] == ["000660"]
