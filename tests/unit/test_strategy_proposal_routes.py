"""전략 제안 저장소 + 데스크 표면(KN-1) 테스트.

핵심: **채택은 구현이 아니다**. 라우트는 제안 파일의 status 만 바꾸고, 응답이 그 사실을 그대로
말한다(``implementation: NOT_STARTED``). 기각은 사유가 없으면 거부한다 — 왜 버렸는지가 기록의 값이다.
"""
from __future__ import annotations

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis.strategy_proposal_store import (
    StrategyProposalStoreError,
    apply_decision,
    proposals_snapshot,
)
from stockbot.shared.contracts.strategy_proposal import (
    CATALOG_VERDICT_EXISTS,
    CATALOG_VERDICT_NOVEL,
    CatalogMatch,
    StrategyProposal,
)
from stockbot.shared.paths import strategy_proposal_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app


@pytest.fixture
def env(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    observe_dir = tmp_path / "observe"
    for path in (state_dir, log_dir, observe_dir):
        path.mkdir()
    client = TestClient(create_app(
        state_dir, log_dir,
        surface_snapshot_path=observe_dir / "surface_snapshot.json",
        observe_dir=observe_dir, inbox_dir=tmp_path / "inbox",
    ))
    return client, observe_dir


def _write_proposal(observe_dir, proposal_id: str, *, verdict=CATALOG_VERDICT_NOVEL, **over):
    base = {
        "proposal_id": proposal_id, "name": "돌파 후 눌림 재진입",
        "source_file": "기법.pdf", "source_file_sha256": "a" * 64,
        "extracted_at": "2026-08-05T00:00:00+00:00",
        "entry_logic": "돌파 후 첫 눌림에서 매수", "exit_logic": "저점 이탈 시 손절",
        "catalog": CatalogMatch(verdict=verdict, machine_verdict=verdict),
    }
    base.update(over)
    proposal = StrategyProposal(**base)
    write_json(strategy_proposal_path(observe_dir, proposal_id), proposal.to_dict())
    return proposal


def test_empty_snapshot_explains_how_to_get_proposals(env):
    client, _observe = env
    body = client.get("/api/strategy_proposals").json()
    assert body["status"] == "EMPTY"
    assert "data/inbox/reports/" in body["blank_reason"]
    assert body["counts"]["total"] == 0


def test_novel_proposals_lead_and_existing_ones_are_grouped_separately(env):
    """신규·변형이 앞줄이고 '이미 있음'은 접힌 자리 — 새 아이디어가 더미에 묻히지 않게."""
    client, observe = env
    _write_proposal(observe, "a" * 32, verdict=CATALOG_VERDICT_NOVEL)
    _write_proposal(observe, "b" * 32, verdict=CATALOG_VERDICT_EXISTS, name="전고점 돌파")
    body = client.get("/api/strategy_proposals").json()
    assert body["counts"] == {"total": 2, "pending_new": 1, "pending_existing": 1, "decided": 0}
    assert body["pending_new"][0]["catalog"]["verdict"] == CATALOG_VERDICT_NOVEL
    assert body["pending_existing"][0]["name"] == "전고점 돌파"


def test_adopt_records_the_decision_without_starting_implementation(env):
    client, observe = env
    _write_proposal(observe, "c" * 32)
    response = client.post("/api/strategy_proposals/decision",
                           json={"proposal_id": "c" * 32, "decision": "ADOPTED"})
    body = response.json()
    assert (response.status_code, body["ok"], body["status"]) == (200, True, "ADOPTED")
    assert body["implementation"].startswith("NOT_STARTED")
    listed = client.get("/api/strategy_proposals").json()
    assert listed["counts"]["decided"] == 1
    assert listed["decided"][0]["decided_by"] == "desk"


def test_reject_requires_a_reason(env):
    client, observe = env
    _write_proposal(observe, "d" * 32)
    rejected = client.post("/api/strategy_proposals/decision",
                           json={"proposal_id": "d" * 32, "decision": "REJECTED"})
    assert rejected.status_code == 400
    assert "사유" in rejected.json()["error"]
    ok = client.post("/api/strategy_proposals/decision",
                     json={"proposal_id": "d" * 32, "decision": "REJECTED",
                           "reason": "우리 데이터로 검증 불가"})
    assert ok.json()["decision_reason"] == "우리 데이터로 검증 불가"


def test_unknown_decision_and_missing_proposal_are_rejected(env):
    client, observe = env
    _write_proposal(observe, "e" * 32)
    assert client.post("/api/strategy_proposals/decision",
                       json={"proposal_id": "e" * 32, "decision": "IMPLEMENT"}).status_code == 400
    assert client.post("/api/strategy_proposals/decision",
                       json={"proposal_id": "f" * 32, "decision": "ADOPTED"}).status_code == 400
    assert client.post("/api/strategy_proposals/decision", json={}).status_code == 400


def test_broken_record_is_reported_not_silently_dropped(env):
    client, observe = env
    path = strategy_proposal_path(observe, "1" * 32)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{broken", encoding="utf-8")
    body = client.get("/api/strategy_proposals").json()
    assert body["status"] == "BROKEN"
    assert body["broken"]


def test_decision_preserves_the_catalog_verdict_and_source(tmp_path):
    """결정이 판정·출처를 덮어쓰면 나중에 '무엇을 채택했나'를 답할 수 없다."""
    observe = tmp_path / "observe"
    observe.mkdir()
    original = _write_proposal(observe, "2" * 32, verdict=CATALOG_VERDICT_NOVEL)
    updated = apply_decision(observe, "2" * 32, decision="ADOPTED", actor="desk")
    assert updated.catalog == original.catalog
    assert (updated.source_file, updated.entry_logic) == (
        original.source_file, original.entry_logic,
    )
    assert updated.decided_at


def test_store_rejects_a_decision_outside_the_vocabulary(tmp_path):
    observe = tmp_path / "observe"
    observe.mkdir()
    _write_proposal(observe, "3" * 32)
    with pytest.raises(StrategyProposalStoreError):
        apply_decision(observe, "3" * 32, decision="DUPLICATE")
    with pytest.raises(StrategyProposalStoreError):
        apply_decision(observe, "3" * 32, decision="")


def test_snapshot_of_a_missing_directory_is_empty_not_an_error(tmp_path):
    body = proposals_snapshot(tmp_path / "nope")
    assert body["status"] == "EMPTY"
    assert body["counts"]["total"] == 0
