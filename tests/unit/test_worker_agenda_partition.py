"""STR-10 — 데스크 워커의 시장판 갱신이 **회고 의제 원장 파티션**을 같이 넘기는가.

``holding_events`` 축은 하루 1 lease(``desk_source_health`` cadence 24h)다. 워커가 러너보다 먼저
그 lease 를 소비하면서 파티션을 안 넘기면 그날 실적 당일 재평가 의제(STR-10)가 **영영 기록되지
않는다** — 두 프로세스가 같은 축을 쓰는데 한쪽만 좌표를 아는 배선 결함이다.

네트워크 0: ``refresh_desk_market_data``·``export_surface_snapshot`` 을 seam 으로 잡아 인자만 본다.
"""
from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest

from stockbot.shared.utils.env_loader import Settings

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"


@pytest.fixture()
def worker():
    spec = importlib.util.spec_from_file_location("worker_agenda_partition_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def test_agenda_partition_matches_the_runner_coordinate(worker, monkeypatch, tmp_path):
    from stockbot.app.runner import _resolve_core_rebalance_paths

    ledger = tmp_path / "ledger"
    monkeypatch.setattr(worker, "worker_dirs", lambda: (tmp_path, tmp_path, ledger))
    settings = Settings({"DATA_LEDGER_DIR": str(ledger)}, "test")

    runner_paths = _resolve_core_rebalance_paths(settings)
    assert runner_paths is not None
    runner_dir = Path(runner_paths[0]) / runner_paths[4]

    assert worker._agenda_partition_dir(settings) == runner_dir


def test_live_mode_gets_no_agenda_partition(worker, monkeypatch, tmp_path):
    """live 파티션은 이 원장의 입력 계약이 아니다(러너 ``_resolve_core_rebalance_paths`` 동형)."""
    monkeypatch.setattr(worker, "worker_dirs", lambda: (tmp_path, tmp_path, tmp_path / "ledger"))
    assert worker._agenda_partition_dir(Settings({"TRADE_MODE": "live"}, "test")) is None


def test_desk_refresh_passes_the_partition_down(worker, monkeypatch, tmp_path):
    seen: dict[str, object] = {}

    monkeypatch.setattr(worker, "_surface_settings", lambda: Settings({}, "test"))
    monkeypatch.setattr(worker, "resolve_state_dir", lambda _s: tmp_path)
    monkeypatch.setattr(worker, "_desk_earnings_symbols", lambda _s: [])
    monkeypatch.setattr(
        worker, "_agenda_partition_dir", lambda _s: tmp_path / "ledger" / "counterfactual"
    )
    monkeypatch.setattr(
        worker, "refresh_desk_market_data",
        lambda *_a, **kw: seen.update(kw) or None,
    )
    monkeypatch.setattr(worker, "export_surface_snapshot", lambda *_a, **_k: None)

    assert worker._refresh_snapshot() is True
    assert seen["ledger_partition_dir"] == tmp_path / "ledger" / "counterfactual"
