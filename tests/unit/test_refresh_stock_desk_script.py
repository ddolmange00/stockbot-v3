"""Credential-free one-shot surface refresh after external producer updates."""
from __future__ import annotations

from datetime import UTC, datetime

from scripts.refresh_stock_desk import main, refresh_once

from stockbot.shared.paths import external_broker_snapshot_path, surface_snapshot_path
from stockbot.shared.utils.atomic_json import read_json, write_json
from stockbot.surface.operator_commands import submit_external_position_annotation
from stockbot.surface.surface_export import SurfaceWriterActiveError


def test_refresh_once_projects_external_snapshot_without_network_or_credentials(tmp_path) -> None:
    state = tmp_path / "state"
    observe = tmp_path / "observe"
    ledger = tmp_path / "ledger"
    write_json(external_broker_snapshot_path(state), {
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "external_snapshot_0123456789abcdef01234567",
        "broker": "TOSS",
        "account_id": "toss_acct_0123456789abcdef01234567",
        "observed_at": "2026-07-30T00:20:58+00:00",
        "status": "LIVE",
        "positions": [{
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930", "name": "삼성전자", "market": "KR", "currency": "KRW",
            "quantity": "10", "current_price": "72000.20", "actual_avg_entry": "65000.10",
            "market_value": {"purchase_amount": "650001", "amount": "720002",
                             "amount_after_cost": "719900.3"},
            "profit_loss": {"amount": "70001", "amount_after_cost": "69899.3",
                            "rate": "0.1077", "rate_after_cost": "0.1075"},
            "daily_profit_loss": {"amount": "1000.01", "rate": "0.0141"},
            "cost": {"commission": "101.7", "tax": None},
            "ownership": "MANUAL_EXTERNAL", "execution_authority": "ADVISORY_ONLY",
        }],
    })
    submit_external_position_annotation(
        state,
        row={
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930", "ownership": "MANUAL_EXTERNAL",
            "_position_lane": "MANUAL_EXTERNAL",
        },
        thesis="실적 개선 유지",
        strategy_tag="MANUAL_SWING",
        stop="60000",
        target="80000",
        horizon="2W",
        actor="desk",
        request_id="annotation-refresh-1",
        updated_at="2026-07-30T00:21:30+00:00",
    )

    path = refresh_once(
        state_dir=state,
        observe_dir=observe,
        ledger_dir=ledger,
        learning_dir=tmp_path / "learning",
        trade_mode="shadow",
        now=datetime(2026, 7, 30, 0, 22, tzinfo=UTC),
    )
    snapshot = read_json(path)

    assert path == surface_snapshot_path(observe)
    manual = snapshot["positions"]["lanes"]["MANUAL_EXTERNAL"]
    assert manual["status"] == "LIVE"
    assert manual["items"][0]["current_price"] == "72000.20"
    assert manual["items"][0]["_position_review"]["decision"] == "REVIEW"
    assert manual["items"][0]["_position_review"]["annotation_status"] == "ATTRIBUTED"
    assert manual["items"][0]["_position_detail"]["operator_stop"] == "60000"
    assert snapshot["us_market"]["index_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["kr_index_live"]["status"] == "NOT_REQUESTED"


def test_refresh_main_requires_no_env_file_and_reports_output(tmp_path, capsys) -> None:
    result = main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--ledger-dir", str(tmp_path / "ledger"),
        "--learning-dir", str(tmp_path / "learning"),
        "--trade-mode", "shadow",
    ])
    output = capsys.readouterr().out

    assert result == 0
    assert "surface_snapshot" in output
    assert "env" not in output.lower()


def test_refresh_once_disables_market_brief_archive(monkeypatch, tmp_path) -> None:
    captured = {}

    def fake_export(settings, **kwargs):
        captured.update(kwargs)
        return surface_snapshot_path(tmp_path / "observe")

    monkeypatch.setattr("scripts.refresh_stock_desk.export_surface_snapshot", fake_export)
    refresh_once(
        state_dir=tmp_path / "state",
        observe_dir=tmp_path / "observe",
        ledger_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        trade_mode="shadow",
    )

    assert captured["allow_network_enrichment"] is False
    assert captured["archive_market_brief"] is False
    assert captured["require_inactive_writer"] is True


def test_refresh_main_reports_active_writer_defer(monkeypatch, capsys) -> None:
    monkeypatch.setattr(
        "scripts.refresh_stock_desk.refresh_once",
        lambda **kwargs: (_ for _ in ()).throw(SurfaceWriterActiveError("active")),
    )

    result = main([])
    output = capsys.readouterr().out

    assert result == 0
    assert '"status": "DEFERRED_ACTIVE_WRITER"' in output
