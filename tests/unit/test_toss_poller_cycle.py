"""토스 폴러 사이클(scripts/ops/toss_position_poller.py) — 스냅샷 부재 경로.

네트워크 0: 동기화 호출(``run_sync_once``)·스냅샷 판독을 seam 으로 대체한다. 실계좌 접근 0 ·
주문 경로 무접촉(이 스크립트에는 주문 능력 자체가 없다).
"""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

_REPO = Path(__file__).resolve().parents[2]


@pytest.fixture()
def poller():
    spec = importlib.util.spec_from_file_location(
        "toss_position_poller_under_test", _REPO / "scripts" / "ops" / "toss_position_poller.py"
    )
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    try:
        yield module
    finally:
        sys.modules.pop(spec.name, None)


def test_a_missing_snapshot_does_not_crash_the_cycle(poller, monkeypatch, tmp_path):
    """스냅샷이 없으면 자본 축은 돌지 않고 **사유만** 남는다(UnboundLocalError 로 폴이 죽지 않는다)."""
    monkeypatch.setattr(
        poller, "run_sync_once",
        lambda config, *, http: {"status": "NO_DATA", "snapshot_id": None},
    )
    monkeypatch.setattr(poller, "read_json_or_none", lambda _path: None)

    receipt = poller.run_cycle(
        SimpleNamespace(snapshot_path=tmp_path / "missing.json", event_receipts_dir=tmp_path),
        timeout=1.0,
        state_dir=tmp_path,
        observe_dir=tmp_path,
        ledger_dir=tmp_path,
        learning_dir=tmp_path,
    )

    assert receipt["surface_refresh"] == "NO_SNAPSHOT"
    assert receipt["capital"] == {"status": "NO_SNAPSHOT"}
    assert receipt["follow_up"] == 0
