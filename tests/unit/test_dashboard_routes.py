"""Tests for the Phase 4 read-only dashboard API.

All state/log sources live under tmp_path -- shared/ is never touched. Coverage:
the offline fallback (no producer), a populated snapshot, a corrupt snapshot (must not
crash), the merged event feed, alert derivation, and the read-only guarantee (no write
routes -> POST yields 405).
"""
from __future__ import annotations

import pytest
from fastapi.testclient import TestClient

from dashboard.app import create_app
from dashboard.state_reader import DASHBOARD_STATE_FILE
from engine.measurement.event_logs import ENTRY_DECISION_LOG, PAPER_ORDER_LOG
from engine.shared.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    PositionView,
    SystemStatus,
    WatchlistView,
)
from engine.shared.utils.atomic_json import append_jsonl, write_json


@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


@pytest.fixture
def client(dirs):
    state_dir, log_dir = dirs
    return TestClient(create_app(state_dir, log_dir))


def _full_state() -> DashboardState:
    return DashboardState(
        schema_version=DASHBOARD_STATE_SCHEMA,
        generated_at_utc="2026-05-29T05:00:00+00:00",
        system=SystemStatus(
            loop_running=True, kill_switch_active=False, kill_switch_reason=None,
            data_quality="ok", broker_connection="connected", daily_pnl_krw=12_345.0,
            updated_at_utc="2026-05-29T05:00:00+00:00",
        ),
        positions=(
            PositionView(
                trade_id="t1", symbol="005930", entry_price=70_000.0, current_price=71_000.0,
                r_now=1.0, mfe_r=1.2, mae_r=-0.3, active_sl=70_000.0, tp1_done=True,
                position_state="tp1_locked", next_action="trail",
            ),
        ),
        watchlist=(
            WatchlistView(
                symbol="000660", state="armed", score=82.0, decision="watch_trigger",
                missing_confirmations=("volume",), hard_blocks=(), sl=99_000.0, tp1=105_000.0,
                rr=2.1, spread_pct=0.3, data_age_sec=4.0,
            ),
        ),
    )


# --- offline fallback: no producer has written state -------------------------

class TestOffline:
    def test_status_offline_when_no_state_file(self, client):
        body = client.get("/api/status").json()
        assert body["loop_running"] is False
        assert body["data_quality"] == "unknown"

    def test_positions_and_watchlist_empty_when_offline(self, client):
        assert client.get("/api/positions").json() == []
        assert client.get("/api/watchlist").json() == []

    def test_index_renders_offline(self, client):
        r = client.get("/")
        assert r.status_code == 200
        assert "STOCKBOT V3" in r.text

    def test_stock_chart_offline_non_code(self, client):
        # 비-코드 심볼은 pykrx fetch 미트리거(네트워크 0) → pending 빈 candles(offline-honest).
        r = client.get("/api/stock/chart?symbol=ABC")
        assert r.status_code == 200
        d = r.json()
        assert d["symbol"] == "ABC" and d["available"] is False and d["candles"] == []


# --- populated snapshot ------------------------------------------------------

class TestPopulated:
    def test_status_reflects_snapshot(self, client, dirs):
        state_dir, _ = dirs
        write_json(state_dir / DASHBOARD_STATE_FILE, _full_state().to_dict())
        body = client.get("/api/status").json()
        assert body["loop_running"] is True
        assert body["broker_connection"] == "connected"
        assert body["daily_pnl_krw"] == 12_345.0

    def test_positions_and_watchlist_rows(self, client, dirs):
        state_dir, _ = dirs
        write_json(state_dir / DASHBOARD_STATE_FILE, _full_state().to_dict())
        pos = client.get("/api/positions").json()
        assert len(pos) == 1 and pos[0]["symbol"] == "005930" and pos[0]["r_now"] == 1.0
        wl = client.get("/api/watchlist").json()
        assert wl[0]["state"] == "armed" and wl[0]["missing_confirmations"] == ["volume"]


# --- corrupt snapshot must not crash the dashboard ---------------------------

class TestCorruptResilience:
    def test_corrupt_json_falls_back_offline(self, client, dirs):
        state_dir, _ = dirs
        (state_dir / DASHBOARD_STATE_FILE).write_text("{ not json", encoding="utf-8")
        body = client.get("/api/status").json()
        assert body["loop_running"] is False  # offline, not a 500

    def test_wrong_schema_falls_back_offline(self, client, dirs):
        state_dir, _ = dirs
        write_json(state_dir / DASHBOARD_STATE_FILE, {"schema_version": "dashboard_state.v9"})
        assert client.get("/api/status").json()["loop_running"] is False


# --- orders + merged events --------------------------------------------------

class TestLogs:
    def test_orders_from_paper_log(self, client, dirs):
        _, log_dir = dirs
        append_jsonl(log_dir / PAPER_ORDER_LOG, {
            "filled_at_utc": "2026-05-29T05:01:00+00:00", "symbol": "005930",
            "side": "buy", "order_type": "market", "qty": 10, "fill_price": 70_050.0,
            "net_cash_krw": -700_500.0,
        })
        orders = client.get("/api/orders").json()
        assert len(orders) == 1 and orders[0]["side"] == "buy"

    def test_events_merge_newest_first(self, client, dirs):
        _, log_dir = dirs
        append_jsonl(log_dir / ENTRY_DECISION_LOG, {"decided_at_utc": "2026-05-29T05:00:00+00:00", "symbol": "A"})
        append_jsonl(log_dir / PAPER_ORDER_LOG, {"filled_at_utc": "2026-05-29T05:05:00+00:00", "symbol": "B"})
        events = client.get("/api/events").json()
        assert [e["event_type"] for e in events] == ["paper_order", "entry_decision"]  # newest first

    def test_events_empty_when_no_logs(self, client):
        assert client.get("/api/events").json() == []


# --- alert derivation --------------------------------------------------------

class TestAlerts:
    def test_no_alerts_when_clean(self, client, dirs):
        state_dir, _ = dirs
        write_json(state_dir / DASHBOARD_STATE_FILE, _full_state().to_dict())
        assert client.get("/api/alerts").json() == []

    def test_kill_switch_alert(self, client, dirs):
        state_dir, _ = dirs
        st = _full_state()
        killed = DashboardState(
            schema_version=st.schema_version, generated_at_utc=st.generated_at_utc,
            system=SystemStatus(
                loop_running=True, kill_switch_active=True, kill_switch_reason="daily_loss_limit",
                data_quality="stale", broker_connection="disconnected", daily_pnl_krw=-5.0,
                updated_at_utc=None,
            ),
        )
        write_json(state_dir / DASHBOARD_STATE_FILE, killed.to_dict())
        codes = {a["code"] for a in client.get("/api/alerts").json()}
        assert codes == {"KILL_SWITCH_ON", "DATA_STALE", "BROKER_DISCONNECTED"}


# --- read-only guarantee -----------------------------------------------------

class TestReadOnly:
    @pytest.mark.parametrize("path", ["/api/status", "/api/positions", "/api/orders", "/"])
    def test_post_is_rejected(self, client, path):
        # no write routes exist -> POST must yield 405 Method Not Allowed
        assert client.post(path).status_code == 405

    def test_index_has_no_trade_controls(self, client):
        html = client.get("/").text.lower()
        assert "<form" not in html
        assert 'method="post"' not in html


class TestImprovement:
    """P1-4b: /api/improvement — improvement_loop promotion 기록(offline 기본, live 시 latest+history)."""

    def test_offline_when_no_records(self, tmp_path):
        # 명시 improvement_dir(tmp) → shared/ 미접촉. 기록 없음 = offline.
        state_dir, log_dir = tmp_path / "s", tmp_path / "l"
        state_dir.mkdir()
        log_dir.mkdir()
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        client = TestClient(create_app(state_dir, log_dir, improvement_dir=improvement_dir))
        body = client.get("/api/improvement").json()
        assert body["data_status"] == "offline"
        assert body["latest"] is None

    def test_live_record_surfaced(self, tmp_path):
        state_dir, log_dir = tmp_path / "s", tmp_path / "l"
        state_dir.mkdir()
        log_dir.mkdir()
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        rec = {
            "label": "improve-2026-06-12", "generated_at_utc": "2026-06-12T00:00:00+00:00",
            "git_sha": "deadbeef", "forward_days": 5, "n_cohorts": 2, "cohort_dates": [],
            "n_configs_tested": 1, "significant_tags": ["VCP_DETECTED"],
            "promoted": [{
                "config_name": "tag:VCP_DETECTED", "promoted": True,
                "n_cohorts_cleared": 2, "n_cohorts_evaluated": 2, "summary": "ok",
            }],
            "not_promoted": [], "insufficient_evidence": False,
            "selection_mode": "held_out", "f2_caveat_applies": False, "note": "evidence",
        }
        write_json(improvement_dir / "promotion_record_20260612T000000Z.json", rec)
        client = TestClient(create_app(state_dir, log_dir, improvement_dir=improvement_dir))
        body = client.get("/api/improvement").json()
        assert body["data_status"] == "live"
        assert body["latest"]["label"] == "improve-2026-06-12"
        assert body["latest"]["promoted"][0]["config_name"] == "tag:VCP_DETECTED"

    def test_post_rejected(self, client):
        assert client.post("/api/improvement").status_code == 405
