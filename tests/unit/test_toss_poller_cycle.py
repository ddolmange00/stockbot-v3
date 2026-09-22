"""토스 폴러 사이클(scripts/ops/toss_position_poller.py) — thin 계약.

폴러는 자격증명 GET + 스냅샷/영수증까지만 하고, 후속(원장·자본·표면)은 무키 소비자
(``scripts/ops/toss_snapshot_consumer.py``)에게 마커로 넘긴다. 여기서는 **그 핸드오프**만 고정한다
— 후속 자체의 동작은 ``tests/unit/test_toss_snapshot_consumer.py`` 가 본다.

네트워크 0: 동기화 호출(``run_sync_once``)을 seam 으로 대체한다. 실계좌 접근 0 · 주문 경로 무접촉
(이 스크립트에는 주문 능력 자체가 없다).
"""
from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from stockbot.shared.paths import toss_followup_requests_dir

_REPO = Path(__file__).resolve().parents[2]
_POLLER = (_REPO / "scripts" / "ops" / "toss_position_poller.py").as_posix()


@pytest.fixture()
def poller():
    spec = importlib.util.spec_from_file_location(
        "toss_position_poller_under_test", _POLLER,
    )
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    try:
        yield module
    finally:
        sys.modules.pop(spec.name, None)


def test_a_successful_sync_queues_exactly_one_keyless_follow_up_marker(
    poller, monkeypatch, tmp_path,
):
    """성공한 동기화 1건 = 후속 마커 1건. 마커에는 **동기화 신원만** 담긴다(자격증명·계좌 0)."""
    monkeypatch.setattr(
        poller, "run_sync_once",
        lambda config, *, http: {
            "status": "SUCCEEDED",
            "snapshot_id": "external_snapshot_abc",
            "event_receipt_id": "external_sync_def",
        },
    )

    result = poller.run_cycle(
        SimpleNamespace(snapshot_path=tmp_path / "snapshot.json"),
        timeout=1.0,
        state_dir=tmp_path,
    )

    assert result["status"] == "SUCCEEDED"
    assert result["follow_up"] == "QUEUED"
    markers = sorted(toss_followup_requests_dir(tmp_path).glob("*.json"))
    assert [path.name for path in markers] == [result["follow_up_marker"]]
    payload = json.loads(markers[0].read_text(encoding="utf-8"))
    assert payload["schema_version"] == poller.FOLLOWUP_SCHEMA
    assert payload["sync_id"] == "external_sync_def"
    assert payload["snapshot_id"] == "external_snapshot_abc"
    # 자격증명·계좌·보유 내역은 마커를 타고 흐르지 않는다(소비자는 durable 산출물을 다시 읽는다).
    assert set(payload) == {"schema_version", "sync_id", "snapshot_id", "requested_at"}


def test_a_sync_without_a_new_receipt_queues_nothing_and_says_why(poller, monkeypatch, tmp_path):
    """동기화가 새 영수증을 못 냈으면 후속을 **큐에 넣지 않는다** — '성공'으로 위장하지 않는다."""
    monkeypatch.setattr(
        poller, "run_sync_once",
        lambda config, *, http: {"status": "NO_DATA", "snapshot_id": None},
    )

    result = poller.run_cycle(
        SimpleNamespace(snapshot_path=tmp_path / "missing.json"),
        timeout=1.0,
        state_dir=tmp_path,
    )

    assert result["status"] == "NO_DATA"
    assert result["follow_up"] == "NOT_QUEUED"
    assert result["follow_up_marker"] is None
    assert not list(toss_followup_requests_dir(tmp_path).glob("*.json"))


def test_the_poller_process_loads_no_surface_writer_or_trading_graph():
    """thin 계약의 **런타임** 증거: 별도 인터프리터에서 폴러를 import 한 뒤 ``sys.modules`` 를 본다.

    정적 폐포 가드(``test_process_boundary.py``)만으로는 "AST 는 깨끗한데 함수 안에서 지연 import
    한다"를 못 잡는다. 현재 세션의 ``sys.modules`` 는 다른 테스트가 이미 오염시켰을 수 있으므로
    깨끗한 자식 프로세스에서 측정한다(네트워크·자격증명 0 — import 만 한다).
    """
    probe = (
        "import importlib.util, json, sys;"
        f"spec = importlib.util.spec_from_file_location('p', r'{_POLLER}');"
        "m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m);"
        "print(json.dumps(sorted(k for k in sys.modules if k.split('.')[0] "
        "in ('stockbot', 'scripts'))))"
    )
    completed = subprocess.run(
        [sys.executable, "-c", probe],
        cwd=str(_REPO), capture_output=True, text=True, timeout=180,
    )
    assert completed.returncode == 0, completed.stderr
    loaded = json.loads(completed.stdout.strip().splitlines()[-1])
    forbidden = (
        "stockbot.surface.surface_export",
        "stockbot.app",
        "stockbot.execution",
        "stockbot.risk",
        "stockbot.strategies",
        "stockbot.scenario",
        "stockbot.entry",
        "stockbot.position",
        "stockbot.learning",
        "scripts.refresh_stock_desk",
    )
    hits = [
        name for name in loaded
        if any(name == prefix or name.startswith(prefix + ".") for prefix in forbidden)
    ]
    assert not hits, f"thin 폴러가 무거운 그래프를 적재했다: {hits}"
    # 회귀 락: 분리 전 실측 290 개(프로젝트 모듈)였다. 여유를 두되 다시 커지면 red.
    assert len(loaded) <= 60, f"폴러 프로세스의 프로젝트 모듈 수가 다시 늘었다: {len(loaded)}"
