"""워치리스트 큐레이션 SSOT (D2·S2) — 스토어·등록/제거 규칙·스캔 훅 테스트.

모든 스토어 쓰기는 tmp_path (전역 파일 미접촉). 훅은 실제 candidate.v1 파일을 써서 파싱 경로
그대로 검증(불완전 mock 금지 — 원칙 D). trade-inert·fail-soft 불변식 포함.
"""
from __future__ import annotations

from pathlib import Path

import pytest

from stockbot.app.scan.scan_orchestrator import _update_watchlist_curation
from stockbot.scenario.thesis_tracker import DEFAULT_BLOCK_RISK_TAGS, DEFAULT_MATURATION_TAGS
from stockbot.scenario.watchlist import (
    WatchlistCurationStore,
    WatchlistPolicy,
    WatchlistRecord,
    WatchlistStoreError,
    add_registration,
    auto_action_state_for_reason,
    evaluate_auto_registration,
    evaluate_removal,
    prune,
    remove_registration,
    set_action_state,
    set_classification,
    update_note,
)
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence
from stockbot.shared.contracts.watchlist import (
    WATCHLIST_ACTION_REENTRY_WAIT,
    WATCHLIST_ACTION_SETUP_WAIT,
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
    WatchlistRegistrationProvenance,
)
from stockbot.shared.paths import DATA_STATE_DIR, watchlist_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.strategies.ranking.screeners import SCREENER_TAGS

_SCREENER = SCREENER_TAGS[0]                          # "SCREENER_SWING_QUALITY"
_MATURE = next(iter(DEFAULT_MATURATION_TAGS))         # a real maturation vote
_BLOCK = next(iter(DEFAULT_BLOCK_RISK_TAGS))          # "DISCLOSURE_BLOCK_RISK"


# ── paths SSOT ────────────────────────────────────────────────────────────────


def test_watchlist_path_default_root():
    assert watchlist_path() == Path(DATA_STATE_DIR) / "watchlist.json"


def test_watchlist_path_override_root(tmp_path):
    assert watchlist_path(tmp_path) == tmp_path / "watchlist.json"


# ── 스토어: round-trip / active / fail-loud / version ──────────────────────────


def _rec(
    symbol="A", *, source="auto", d="2026-06-01", active=True, classification=None,
    action_state=None,
):
    return WatchlistRecord(
        symbol=symbol,
        registered_at=d,
        registration_source=source,
        registration_reason="screener:x",
        last_seen=d,
        active=active,
        removed_at=None if active else d,
        removal_reason=None if active else "gone",
        classification=classification,
        action_state=action_state,
    )


def test_store_roundtrip_and_active_symbols(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    recs = {"A": _rec("A"), "B": _rec("B", active=False)}
    store.save(recs)
    loaded = store.load()
    assert set(loaded) == {"A", "B"}
    assert loaded["A"].registration_source == "auto"
    assert store.active_symbols(loaded) == ("A",)   # B inactive → excluded


def test_core_thesis_and_reentry_action_round_trip_as_independent_axes(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    records = add_registration(
        {}, "A", "manual", "analysis:core", on_date="2026-06-01",
        classification=WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
        action_state=WATCHLIST_ACTION_REENTRY_WAIT,
    )
    store.save(records)

    loaded = store.load()["A"]
    assert loaded.classification == WATCHLIST_CLASSIFICATION_CORE_ADMISSION
    assert loaded.action_state == WATCHLIST_ACTION_REENTRY_WAIT
    assert evaluate_removal(
        loaded, block_risk_fired=False, calendar_stale_days=999,
    ) is None


@pytest.mark.parametrize(
    ("legacy_classification", "expected_action"),
    [
        ("short_term_watch", WATCHLIST_ACTION_SETUP_WAIT),
        ("reentry_watch", WATCHLIST_ACTION_REENTRY_WAIT),
    ],
)
def test_legacy_action_classification_migrates_on_load(
    tmp_path, legacy_classification, expected_action
):
    path = watchlist_path(tmp_path)
    write_json(path, {
        "version": 1,
        "records": {
            "A": {
                **_rec("A").to_dict(),
                "classification": legacy_classification,
            },
        },
    })

    record = WatchlistCurationStore(path).load()["A"]
    assert record.classification is None
    assert record.action_state == expected_action


def test_store_absent_is_cold_empty(tmp_path):
    assert WatchlistCurationStore(watchlist_path(tmp_path)).load() == {}


def test_store_corrupt_json_fails_loud(tmp_path):
    p = watchlist_path(tmp_path)
    p.write_text("{not json", encoding="utf-8")
    with pytest.raises(WatchlistStoreError):
        WatchlistCurationStore(p).load()


def test_store_wrong_version_fails_loud(tmp_path):
    p = watchlist_path(tmp_path)
    write_json(p, {"version": 999, "records": {}})
    with pytest.raises(WatchlistStoreError):
        WatchlistCurationStore(p).load()


def test_store_key_symbol_mismatch_fails_loud(tmp_path):
    p = watchlist_path(tmp_path)
    write_json(p, {"version": 1, "records": {"A": _rec("B").to_dict()}})
    with pytest.raises(WatchlistStoreError):
        WatchlistCurationStore(p).load()


def test_record_inactive_without_removed_at_rejected():
    with pytest.raises(WatchlistStoreError):
        WatchlistRecord("A", "2026-06-01", "auto", "x", "2026-06-01", active=False)


def test_record_bad_source_rejected():
    with pytest.raises(WatchlistStoreError):
        WatchlistRecord("A", "2026-06-01", "bogus", "x", "2026-06-01")


# ── add / remove / idempotency / re-activation ─────────────────────────────────


def test_add_creates_record():
    recs = add_registration({}, "A", "auto", "screener:x", on_date="2026-06-01")
    assert recs["A"].active is True
    assert recs["A"].registered_at == "2026-06-01"
    assert recs["A"].last_seen == "2026-06-01"


def test_add_active_is_idempotent_but_refreshes_last_seen():
    recs = add_registration({}, "A", "auto", "screener:x", on_date="2026-06-01")
    recs2 = add_registration(recs, "A", "auto", "screener:x", on_date="2026-06-05")
    assert len(recs2) == 1                       # no duplicate record
    assert recs2["A"].registered_at == "2026-06-01"   # first registration preserved
    assert recs2["A"].last_seen == "2026-06-05"        # liveness touch


def test_add_stamps_capture_price_and_preserves_first():
    # 신규 등록 = 관측시점 캡처가 각인.
    recs = add_registration({}, "A", "auto", "x", on_date="2026-06-01", capture_price=100.0)
    assert recs["A"].capture_price == 100.0
    # active touch = 첫 등록가 보존(이후 캡처가로 덮지 않음).
    recs2 = add_registration(recs, "A", "auto", "x", on_date="2026-06-05", capture_price=130.0)
    assert recs2["A"].capture_price == 100.0
    # 구 레코드(capture None)에 touch 시 backfill 허용.
    recs3 = add_registration({}, "A", "auto", "x", on_date="2026-06-01")
    assert recs3["A"].capture_price is None
    recs3 = add_registration(recs3, "A", "auto", "x", on_date="2026-06-05", capture_price=55.0)
    assert recs3["A"].capture_price == 55.0


def test_add_stamps_scan_strategy_and_preserves_first():
    # 신규 등록 = 스캔 전략 provenance 각인 (감시 품질 슬라이스 2026-07-19).
    recs = add_registration(
        {}, "A", "auto", "x", on_date="2026-06-01", scan_strategy="SCREENER_CLOSE_BET"
    )
    assert recs["A"].scan_strategy == "SCREENER_CLOSE_BET"
    # active touch = 첫 등록 전략 보존(이후 값으로 덮지 않음).
    recs2 = add_registration(
        recs, "A", "auto", "x", on_date="2026-06-05", scan_strategy="OTHER_STRAT"
    )
    assert recs2["A"].scan_strategy == "SCREENER_CLOSE_BET"
    # 구 레코드(None)에 touch 시 backfill 허용 — 기존 83건 소급 채움 경로.
    recs3 = add_registration({}, "A", "auto", "x", on_date="2026-06-01")
    assert recs3["A"].scan_strategy is None
    recs3 = add_registration(
        recs3, "A", "auto", "x", on_date="2026-06-05", scan_strategy="SWING_BREAKOUT"
    )
    assert recs3["A"].scan_strategy == "SWING_BREAKOUT"
    # 빈 문자열 = None 정규화(날조 방지).
    recs4 = add_registration({}, "B", "auto", "x", on_date="2026-06-01", scan_strategy="")
    assert recs4["B"].scan_strategy is None


def test_registration_provenance_roundtrips_and_first_identity_is_immutable():
    first = WatchlistRegistrationProvenance(
        source_context="DISCOVER",
        symbol="005930",
        market="KR",
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        bar_revision="bars_111111111111111111111111",
        feature_revision="features.rev1",
        workspace_id="workspace-1",
        analysis_id="analysis-1",
        analysis_revision="analysis.rev1",
        evidence_set_id="evidence-1",
    )
    later = WatchlistRegistrationProvenance(
        source_context="AUTO",
        symbol="005930",
        market="KR",
        scenario_id="scenario-2",
        scenario_revision="scenario.rev2",
    )

    records = add_registration(
        {}, "005930", "manual", "review", on_date="2026-07-30",
        registration_provenance=first,
    )
    touched = add_registration(
        records, "005930", "manual", "review again", on_date="2026-07-31",
        registration_provenance=later,
    )

    assert touched["005930"].registration_provenance == first
    assert WatchlistRecord.from_dict(touched["005930"].to_dict()).registration_provenance == first


def test_registration_provenance_rejects_partial_candidate_identity():
    with pytest.raises(ValueError, match="candidate identity"):
        WatchlistRegistrationProvenance(
            source_context="DISCOVER",
            symbol="005930",
            market="KR",
            candidate_id="scan-1:005930",
        )


def test_watchlist_record_rejects_cross_symbol_registration_provenance():
    provenance = WatchlistRegistrationProvenance(
        source_context="DISCOVER",
        symbol="000660",
        market="KR",
        candidate_id="scan-1:000660",
        scan_run_id="scan-1",
        bar_revision="bars_111111111111111111111111",
    )

    with pytest.raises(WatchlistStoreError, match="provenance symbol"):
        add_registration(
            {}, "005930", "manual", "review", on_date="2026-07-30",
            registration_provenance=provenance,
        )


def test_capture_price_roundtrip():
    rec = add_registration({}, "A", "auto", "x", on_date="2026-06-01", capture_price=100.0)["A"]
    from stockbot.scenario.watchlist import WatchlistRecord
    assert WatchlistRecord.from_dict(rec.to_dict()).capture_price == 100.0
    # 구 스키마(capture_price 키 없음) 로드 → None(소급 불가·비크래시).
    d = rec.to_dict()
    d.pop("capture_price")
    assert WatchlistRecord.from_dict(d).capture_price is None


def test_add_reactivates_removed_record():
    recs = add_registration({}, "A", "auto", "x", on_date="2026-06-01")
    recs = remove_registration(recs, "A", "stale:6d", on_date="2026-06-08")
    assert recs["A"].active is False
    recs = add_registration(recs, "A", "auto", "screener:y", on_date="2026-06-10")
    assert recs["A"].active is True
    assert recs["A"].removed_at is None
    assert recs["A"].registered_at == "2026-06-10"     # re-registration date


def test_remove_absent_is_noop():
    assert remove_registration({}, "A", "x", on_date="2026-06-01") == {}


def test_remove_already_inactive_is_noop():
    recs = add_registration({}, "A", "auto", "x", on_date="2026-06-01")
    recs = remove_registration(recs, "A", "gone", on_date="2026-06-08")
    again = remove_registration(recs, "A", "gone-again", on_date="2026-06-09")
    assert again["A"].removed_at == "2026-06-08"        # unchanged


def test_manual_note_and_classification_round_trip_without_changing_membership(tmp_path):
    recs = add_registration({}, "A", "manual", "review", on_date="2026-06-01")
    recs = update_note(recs, "A", "실적 발표 후 재검토")
    recs = set_classification(recs, "A", "earnings_watch")

    assert recs["A"].active is True
    assert recs["A"].user_note == "실적 발표 후 재검토"
    assert recs["A"].classification == "earnings_watch"
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    store.save(recs)
    assert store.load()["A"] == recs["A"]


def test_note_or_classification_requires_existing_active_membership():
    with pytest.raises(WatchlistStoreError):
        update_note({}, "A", "note")
    inactive = remove_registration(
        add_registration({}, "A", "manual", "review", on_date="2026-06-01"),
        "A", "done", on_date="2026-06-02",
    )
    with pytest.raises(WatchlistStoreError):
        set_classification(inactive, "A", "x")


def test_prune_drops_only_past_retention():
    recs = add_registration({}, "A", "auto", "x", on_date="2026-06-01")
    recs = remove_registration(recs, "A", "gone", on_date="2026-06-08")
    # retention 30 days: still within window
    assert "A" in prune(recs, 30, on_date="2026-06-20")
    # past retention → dropped
    assert "A" not in prune(recs, 30, on_date="2026-07-20")


def test_prune_keeps_active_records():
    recs = add_registration({}, "A", "auto", "x", on_date="2026-06-01")
    assert "A" in prune(recs, 30, on_date="2027-01-01")   # active never pruned


# ── 등록 게이트 분기표 (원칙 H) ────────────────────────────────────────────────


class _Cand:
    def __init__(self, symbol, votes=(), score=0.0):
        self.symbol = symbol
        self.engine_votes = tuple(votes)
        self.context_score = score


def test_auto_registration_screener_cohort():
    assert evaluate_auto_registration(_Cand("A", [_SCREENER])) == f"screener:{_SCREENER}"


def test_auto_registration_reason_maps_to_action_not_core_quality():
    for reason in (
        f"screener:{_SCREENER}",
        f"maturation:{_MATURE}",
        "deep_entry:unreachable",
        "scenario_unfilled:US-S02_52W_HIGH_PULLBACK",
    ):
        assert auto_action_state_for_reason(reason) == WATCHLIST_ACTION_SETUP_WAIT
    assert auto_action_state_for_reason("analysis:quality") is None


def test_auto_action_backfills_but_never_overwrites_operator_action():
    records = add_registration(
        {},
        "A",
        "auto",
        "scenario_unfilled:S1",
        on_date="2026-06-01",
        action_state=WATCHLIST_ACTION_SETUP_WAIT,
    )
    assert records["A"].classification is None
    assert records["A"].action_state == WATCHLIST_ACTION_SETUP_WAIT
    records = set_action_state(records, "A", WATCHLIST_ACTION_REENTRY_WAIT)
    records = add_registration(
        records,
        "A",
        "auto",
        "scenario_unfilled:S1",
        on_date="2026-06-02",
        action_state=WATCHLIST_ACTION_SETUP_WAIT,
    )
    assert records["A"].action_state == WATCHLIST_ACTION_REENTRY_WAIT


def test_auto_registration_maturation_tag():
    assert evaluate_auto_registration(_Cand("A", [_MATURE])) == f"maturation:{_MATURE}"


def test_auto_registration_score_cut_default_off():
    # 높은 score라도 컷 미설정(기본 None) → 등록 안 함
    assert evaluate_auto_registration(_Cand("A", ["FOO"], score=99.0)) is None


def test_auto_registration_entry_unreachable_routes_to_watchlist():
    """SH-3.1a(owner): 도달 불가 진입으로 시나리오를 안 만든 후보 = "진입 못 한 좋은 주식" → 워치리스트."""
    c = _Cand("A")
    c.scenario_gap_reason = "entry_unreachable"
    assert evaluate_auto_registration(c) == "deep_entry:unreachable"
    # 다른 gap 사유·미스탬프(속성 부재)는 이 규칙 미해당
    c2 = _Cand("B")
    c2.scenario_gap_reason = "trail_mode"
    assert evaluate_auto_registration(c2) is None
    assert evaluate_auto_registration(_Cand("C")) is None


def test_auto_registration_score_cut_active():
    pol = WatchlistPolicy(score_cut=85.0)
    assert evaluate_auto_registration(_Cand("A", ["FOO"], score=90.0), pol) == "score>=85.0"
    assert evaluate_auto_registration(_Cand("B", ["FOO"], score=80.0), pol) is None


def test_auto_registration_none_qualifies():
    assert evaluate_auto_registration(_Cand("A", ["FOO"])) is None


def test_auto_registration_screener_precedes_maturation():
    reason = evaluate_auto_registration(_Cand("A", [_SCREENER, _MATURE]))
    assert reason.startswith("screener:")


# ── 제거 분기표 (원칙 H) ───────────────────────────────────────────────────────


def test_removal_block_risk_removes_auto():
    r = _rec("A", source="auto")
    reason = evaluate_removal(r, block_risk_fired=True, calendar_stale_days=0, block_risk_reason=_BLOCK)
    assert reason == f"block_risk:{_BLOCK}"


def test_removal_block_risk_removes_manual_too():
    r = _rec("A", source="manual")
    reason = evaluate_removal(r, block_risk_fired=True, calendar_stale_days=0, block_risk_reason=_BLOCK)
    assert reason == f"block_risk:{_BLOCK}"      # 안전 우선 — 수동도 제거


def test_removal_stale_auto_only():
    r = _rec("A", source="auto")
    assert evaluate_removal(r, block_risk_fired=False, calendar_stale_days=5) == "stale:5d"


def test_removal_stale_manual_exempt():
    r = _rec("A", source="manual")
    assert evaluate_removal(r, block_risk_fired=False, calendar_stale_days=99) is None


def test_removal_stale_auto_core_is_exempt_but_block_risk_still_removes():
    r = _rec(
        "A",
        source="auto",
        classification=WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
    )
    assert evaluate_removal(r, block_risk_fired=False, calendar_stale_days=999) is None
    assert evaluate_removal(
        r,
        block_risk_fired=True,
        calendar_stale_days=999,
        block_risk_reason=_BLOCK,
    ) == f"block_risk:{_BLOCK}"


def test_removal_stale_boundary_day():
    r = _rec("A", source="auto")
    assert evaluate_removal(r, block_risk_fired=False, calendar_stale_days=4) is None   # < 5
    assert evaluate_removal(r, block_risk_fired=False, calendar_stale_days=5) == "stale:5d"


def test_policy_retention_must_exceed_stale():
    with pytest.raises(WatchlistStoreError):
        WatchlistPolicy(stale_days=10, retention_days=5)


# ── 스캔 훅 (_update_watchlist_curation) — 실 candidate 파일 경로 ─────────────────


def _cand_item(symbol, *, votes=(), ctx=80.0, evidence=None):
    return CandidateItem(
        symbol=symbol,
        rank=1,
        context_score=ctx,
        intraday_potential_score=70.0,
        swing_context_score=ctx,
        candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=70000.0),
        activation_required=("level_respect",),
        risk_flags=(),
        engine_votes=tuple(votes),
        candidate_evidence=evidence,
    )


def _write_candidate_file(path, trading_date, items):
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market="KR",
        scan_mode="CLOSE",
        created_at_utc=f"{trading_date}T06:00:00+00:00",
        expires_at=f"{trading_date}T22:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="fake"),
        candidates=tuple(items),
    )
    write_json(path, cf.to_dict())


def test_hook_registers_qualifying_candidate(tmp_path):
    cpath = tmp_path / "cand.json"
    _write_candidate_file(cpath, "2026-06-01", [_cand_item("A", votes=(_MATURE,)), _cand_item("B")])
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    _update_watchlist_curation(store, cpath, policy=None, run_id="r1")
    loaded = store.load()
    assert store.active_symbols(loaded) == ("A",)      # B did not qualify
    assert loaded["A"].registration_reason == f"maturation:{_MATURE}"
    assert loaded["A"].classification is None
    assert loaded["A"].action_state == WATCHLIST_ACTION_SETUP_WAIT


def test_scan_hook_pins_exact_candidate_evidence_in_registration(tmp_path):
    evidence = CandidateEvidence(
        candidate_id="scan-1:A",
        scan_run_id="scan-1",
        symbol="A",
        market="KR",
        selection_rank=1,
        display_rank=1,
        origin="universe",
        pit_cutoff="2026-06-01T06:00:00+00:00",
        feature_revision="features.rev1",
        bar_revision="bars_111111111111111111111111",
    )
    cpath = tmp_path / "cand.json"
    _write_candidate_file(
        cpath, "2026-06-01", [_cand_item("A", votes=(_MATURE,), evidence=evidence)]
    )

    store = WatchlistCurationStore(watchlist_path(tmp_path))
    _update_watchlist_curation(store, cpath, policy=None, run_id="r1")

    provenance = store.load()["A"].registration_provenance
    assert provenance is not None
    assert provenance.source_context == "AUTO_SCAN"
    assert provenance.candidate_id == "scan-1:A"
    assert provenance.scan_run_id == "scan-1"
    assert provenance.bar_revision == "bars_111111111111111111111111"
    assert provenance.feature_revision == "features.rev1"


def test_hook_stale_removes_when_symbol_stops_qualifying(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    # day 1: qualifies → registered
    c1 = tmp_path / "c1.json"
    _write_candidate_file(c1, "2026-06-01", [_cand_item("A", votes=(_MATURE,))])
    _update_watchlist_curation(store, c1, policy=None, run_id="r1")
    assert store.active_symbols(store.load()) == ("A",)
    # day 8 (7 calendar days later): A absent from candidates → stale (>=5) → removed
    c2 = tmp_path / "c2.json"
    _write_candidate_file(c2, "2026-06-08", [_cand_item("Z")])
    _update_watchlist_curation(store, c2, policy=None, run_id="r2")
    loaded = store.load()
    assert store.active_symbols(loaded) == ()
    assert loaded["A"].removal_reason == "stale:7d"


def test_hook_stale_keeps_operator_classified_core_indefinitely(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    c1 = tmp_path / "c1.json"
    _write_candidate_file(c1, "2026-06-01", [_cand_item("A", votes=(_MATURE,))])
    _update_watchlist_curation(store, c1, policy=None, run_id="r1")
    records = set_classification(
        store.load(), "A", WATCHLIST_CLASSIFICATION_CORE_ADMISSION
    )
    store.save(records)

    c2 = tmp_path / "c2.json"
    _write_candidate_file(c2, "2027-06-01", [_cand_item("Z")])
    _update_watchlist_curation(store, c2, policy=None, run_id="r2")

    record = store.load()["A"]
    assert record.active is True
    assert record.classification == WATCHLIST_CLASSIFICATION_CORE_ADMISSION


def test_hook_requalification_keeps_fresh(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    c1 = tmp_path / "c1.json"
    _write_candidate_file(c1, "2026-06-01", [_cand_item("A", votes=(_MATURE,))])
    _update_watchlist_curation(store, c1, policy=None, run_id="r1")
    # day 8: A qualifies AGAIN → last_seen refreshed → not stale
    c2 = tmp_path / "c2.json"
    _write_candidate_file(c2, "2026-06-08", [_cand_item("A", votes=(_MATURE,))])
    _update_watchlist_curation(store, c2, policy=None, run_id="r2")
    assert store.active_symbols(store.load()) == ("A",)


def test_hook_block_risk_removes_immediately(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    c1 = tmp_path / "c1.json"
    _write_candidate_file(c1, "2026-06-01", [_cand_item("A", votes=(_MATURE,))])
    _update_watchlist_curation(store, c1, policy=None, run_id="r1")
    # next day: A reappears WITH a block-risk disclosure tag → removed immediately (not stale-gated)
    c2 = tmp_path / "c2.json"
    _write_candidate_file(c2, "2026-06-02", [_cand_item("A", votes=(_MATURE, _BLOCK))])
    _update_watchlist_curation(store, c2, policy=None, run_id="r2")
    loaded = store.load()
    assert store.active_symbols(loaded) == ()
    assert loaded["A"].removal_reason == f"block_risk:{_BLOCK}"


def test_hook_fail_soft_on_broken_store(tmp_path):
    cpath = tmp_path / "cand.json"
    _write_candidate_file(cpath, "2026-06-01", [_cand_item("A", votes=(_MATURE,))])

    class _BrokenStore:
        def load(self):
            raise OSError("boom")

    # must NOT raise — curation is a derived layer (fail-soft)
    _update_watchlist_curation(_BrokenStore(), cpath, policy=None, run_id="r1")


def test_hook_missing_candidate_file_is_noop(tmp_path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    _update_watchlist_curation(store, tmp_path / "absent.json", policy=None, run_id="r1")
    assert not store.path.exists()                     # no file written when source absent
