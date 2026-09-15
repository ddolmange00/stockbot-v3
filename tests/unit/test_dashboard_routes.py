"""Tests for the read-only dashboard API after S6-B1 surface re-sourcing.

The dashboard now reads ONE surface snapshot (``surface_snapshot.v1``, produced by
``trade.infra.surface_export``) directly — no loop ``dashboard.json``, no candidate glob.
All state sources live under tmp_path (shared/ is never touched). Coverage: the offline
fallback (no producer), a populated snapshot rendered even when the bot is OFF (no heartbeat),
honest-blank vs broken-blank distinction (통점 e), a corrupt snapshot (must not crash), alert
derivation, and the read-only guarantee (no write routes -> POST yields 405).
"""
from __future__ import annotations

import json
import os
import re
import subprocess
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

import pytest
from fastapi.testclient import TestClient

from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app

_SNAPSHOT_NAME = "surface_snapshot.json"


@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


@pytest.fixture
def snapshot_path(tmp_path):
    return tmp_path / "observe" / _SNAPSHOT_NAME


@pytest.fixture
def client(dirs, snapshot_path):
    state_dir, log_dir = dirs
    return TestClient(create_app(state_dir, log_dir, surface_snapshot_path=snapshot_path))


def _surface_doc(**over: Any) -> dict[str, Any]:
    """유효한 surface_snapshot.v1 문서(생산자 섹션 형상 미러). override 로 섹션 교체."""
    doc: dict[str, Any] = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-06-15T05:00:00+00:00",
        "system": {
            "loop_running": False, "loops": {
                "order": {"present": False, "alive": False},
                "observe": {"present": False, "alive": False},
            },
            "kill_switch_active": False, "kill_switch_reason": None,
            "mode": "shadow", "env": "", "error": None,
        },
        "performance": {
            "daily_realized_pnl_krw": 1234.0, "realized_pnl_date": "2026-06-15",
            "peak_equity_krw": 500000.0, "open_position_count": 1,
            "book_source": "shadow_book", "pnl_basis": "net", "blank_reason": None, "error": None,
        },
        "positions": {
            "rows": [{
                "trade_id": "counterfactual-x", "symbol": "005930", "entry_price": 70000.0,
                "current_price": 71000.0, "r_now": None, "mfe_r": None, "mae_r": None,
                "active_sl": 69000.0, "tp1_done": True, "position_state": "tp1_locked",
                "next_action": "", "strategy_id": "S04_swing_breakout", "playbook": None,
            }],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        },
        "scenarios": {
            "watching": [{
                "scenario_id": "sc1", "symbol": "000660", "playbook": "value_pullback_buy",
                "archetype": "pullback", "state": "watch", "style": "SWING",
                "scan_strategy": "SCREENER_SWING_QUALITY", "entry_strategy": "SUPPORT_WAIT",
                "entry1": 100.0, "entry2": 95.0, "stop": 90.0, "target": 120.0,
                "zone_lo": 99.0, "zone_hi": 105.0, "scenario_gap_reason": "no_pullback_geometry",
                "expires_at": None,
            }],
            "entered": [], "blank_reason": None, "error": None,
        },
        "watchlist": {
            "rows": [{
                "symbol": "005930", "registered_at": "2026-06-15", "registration_source": "manual",
                "registration_reason": "owner note", "last_seen": "2026-06-15", "active": True,
                "scan_strategy": None, "removed_at": None, "removal_reason": None,
            }],
            "blank_reason": None, "error": None,
        },
        "candidates": {
            "latest_file": "KR_PREMARKET_20260615.json",
            "created_at_utc": "2026-06-15T00:00:00+00:00", "count": 1,
            "top": [{"rank": 1, "symbol": "005930", "context_score": 82.0}],
            "trading_date": "2026-06-15", "scan_mode": "PREMARKET", "expires_at": None,
            "age_minutes": 30.0, "freshness": "fresh", "top_score": 82.0,
            "data_quality": {"status": "ok", "provider": "kis", "stale_symbol_count": 0},
            "provenance": {"git_sha": "abc123", "generator": "scanner", "run_id": "r1"},
            "blank_reason": None, "error": None,
        },
    }
    doc.update(over)
    return doc


# --- offline fallback: no producer has exported the snapshot ------------------
class TestOffline:
    def test_status_offline_when_no_snapshot(self, client):
        # W0: 구 섹션별 라우트 6종 제거(프론트 호출 0) — 검증은 /api/surface 경유로 동일 유지.
        snap = client.get("/api/surface").json()
        assert snap["system"]["loop_running"] is False
        assert snap["data_status"] == "offline"

    def test_sections_honest_blank_when_offline(self, client):
        snap = client.get("/api/surface").json()
        pos = snap["positions"]
        assert pos["rows"] == [] and pos["error"] is None and pos["blank_reason"]
        wl = snap["watchlist"]
        assert wl["rows"] == [] and wl["error"] is None and wl["blank_reason"]
        scen = snap["scenarios"]
        assert scen["watching"] == [] and scen["error"] is None
        cand = snap["candidates"]
        assert cand["count"] == 0 and cand["error"] is None and cand["blank_reason"]

    def test_root_serves_desk_shell_offline(self, client):
        """index.html 은퇴(2026-08-16) — `/` 와 `/desk` 는 같은 데스크 셸을 서빙한다."""
        r = client.get("/")
        assert r.status_code == 200
        assert "STOCK DESK" in r.text
        assert r.text == client.get("/desk").text

    def test_root_chart_requests_pin_bar_set_id_and_do_not_describe_scraper_fetch(self, client):
        text = client.get("/").text

        assert "bar_set_id" in text
        assert "pykrx 백그라운드" not in text

    def test_stock_chart_offline_non_code(self, client):
        r = client.get("/api/stock/chart?symbol=ABC")
        assert r.status_code == 200
        d = r.json()
        assert d["symbol"] == "ABC" and d["available"] is False and d["candles"] == []
        assert d["error"] == "BAR_SET_ID_REQUIRED"


# --- populated snapshot: renders even when the bot is OFF (통점 e) ------------
class TestPopulated:
    def test_stock_chart_route_requires_and_returns_exact_surface_bar_set(
        self, client, snapshot_path
    ):
        from tests.unit.test_chart_series import _series

        series = _series().to_dict()
        write_json(snapshot_path, _surface_doc(
            chart_series={"status": "VALID", "count": 1, "items": [series], "errors": []}
        ))

        missing = client.get("/api/stock/chart?symbol=005930").json()
        exact = client.get(
            f"/api/stock/chart?symbol=005930&bar_set_id={series['bar_set_id']}"
        ).json()

        assert missing["error"] == "BAR_SET_ID_REQUIRED"
        assert exact["available"] is True
        assert exact["bar_set_id"] == series["bar_set_id"]
        assert exact["candles"][-1]["time"] == "2026-07-29"

    def test_stock_chart_route_loads_exact_dense_minute_revision_from_store(
        self, dirs, snapshot_path, tmp_path
    ):
        from stockbot.analysis.build_chart_series import build_intraday_chart_series
        from stockbot.analysis.chart_series_store import ChartSeriesStore
        from tests.unit.test_chart_series import _intraday_bars

        observe_dir = tmp_path / "observe"
        series = build_intraday_chart_series(
            symbol="005930", market="KR", interval="1m", adjusted=False,
            timezone="Asia/Seoul", session="KRX_INTRADAY",
            source="kis_daily_minute_history", as_of="2026-07-31T06:40:00+00:00",
            gap_count=None, bars=_intraday_bars(),
        )
        ChartSeriesStore(observe_dir).save(series)
        # Dense 1m은 compact surface에 중복 투영되지 않는다. exact immutable revision을
        # API가 store에서 직접 읽어야만 이 요청이 성공한다.
        write_json(snapshot_path, _surface_doc(
            chart_series={"status": "EMPTY", "count": 0, "items": [], "errors": []}
        ))
        state_dir, log_dir = dirs
        client = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            observe_dir=observe_dir,
        ))

        exact = client.get(
            f"/api/stock/chart?symbol=005930&interval=1m&bar_set_id={series.bar_set_id}"
        ).json()

        assert exact["available"] is True
        assert exact["bar_set_id"] == series.bar_set_id
        assert exact["interval"] == "1m"
        assert exact["candles"][-1]["timestamp"] is not None

    def test_stock_chart_latest_route_reads_latest_pointer_for_display(
        self, dirs, snapshot_path, tmp_path
    ):
        from stockbot.analysis.chart_series_store import ChartSeriesStore
        from tests.unit.test_chart_series import _series

        observe_dir = tmp_path / "observe"
        series = _series()
        ChartSeriesStore(observe_dir).save(series)
        state_dir, log_dir = dirs
        client = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            observe_dir=observe_dir,
        ))

        latest = client.get(
            "/api/stock/chart/latest?market=KR&symbol=005930"
            "&decision_bar_set_id=older-bars"
        ).json()

        assert latest["available"] is True
        assert latest["identity_status"] == "DISPLAY_LATEST"
        assert latest["bar_set_id"] == series.bar_set_id
        assert latest["decision_bar_set_id"] == "older-bars"

    def test_stock_chart_route_validates_full_overlay_identity(self, client, snapshot_path):
        from tests.unit.test_chart_series import _series
        from tests.unit.test_stock_chart_reader import _exact_overlay_snapshot

        series = _series().to_dict()
        write_json(snapshot_path, _surface_doc(**_exact_overlay_snapshot(series)))
        query = (
            f"symbol=005930&bar_set_id={series['bar_set_id']}&workspace_id=workspace-1"
            "&scenario_id=scenario-1&scenario_revision=scenario.rev1&position_id=trade-1"
        )

        exact = client.get(f"/api/stock/chart?{query}").json()
        sibling = client.get(
            f"/api/stock/chart?{query.replace('scenario-1', 'scenario-sibling')}"
        ).json()

        assert exact["identity_status"] == "EXACT"
        assert exact["overlays"]["position"]["position_id"] == "trade-1"
        assert sibling["available"] is False
        assert sibling["error"] == "POSITION_SCENARIO_IDENTITY_MISMATCH"

    def test_stock_chart_route_replays_exact_candidate_match_set(self, client, snapshot_path):
        from tests.unit.test_chart_series import _series
        from tests.unit.test_stock_chart_reader import _exact_overlay_snapshot

        series = _series().to_dict()
        write_json(snapshot_path, _surface_doc(**_exact_overlay_snapshot(series)))
        query = (
            f"symbol=005930&bar_set_id={series['bar_set_id']}&workspace_id=workspace-1"
            "&candidate_id=scan-1%3A005930&match_set_id=match-set-1"
        )

        exact = client.get(f"/api/stock/chart?{query}").json()

        assert exact["identity_status"] == "EXACT"
        assert len(exact["overlays"]["scenarios"]) == 2

    def test_status_reflects_snapshot(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        snap = client.get("/api/surface").json()
        assert snap["data_status"] == "live"
        assert snap["system"]["mode"] == "shadow"
        assert snap["system"]["kill_switch_active"] is False

    def test_positions_render_bot_off(self, client, snapshot_path):
        # loop_running=False (봇 off) 여도 마지막 스냅샷 포지션이 렌더된다.
        write_json(snapshot_path, _surface_doc())
        pos = client.get("/api/surface").json()["positions"]
        assert pos["book_source"] == "shadow_book"
        assert len(pos["rows"]) == 1 and pos["rows"][0]["symbol"] == "005930"
        assert pos["rows"][0]["current_price"] == 71000.0  # shadow last_seen surfaced

    def test_watchlist_and_scenarios_render(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        snap = client.get("/api/surface").json()
        wl = snap["watchlist"]
        assert wl["rows"][0]["symbol"] == "005930"
        assert wl["rows"][0]["registration_source"] == "manual"
        scen = snap["scenarios"]
        w = scen["watching"][0]
        assert w["scan_strategy"] == "SCREENER_SWING_QUALITY"   # 2단 라벨 1차
        assert w["entry_strategy"] == "SUPPORT_WAIT"            # 2단 라벨 2차
        assert w["entry1"] == 100.0 and w["stop"] == 90.0       # 시나리오 좌표
        assert w["scenario_gap_reason"] == "no_pullback_geometry"

    def test_candidates_carry_scanner_status(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        cand = client.get("/api/surface").json()["candidates"]
        assert cand["count"] == 1 and cand["top"][0]["symbol"] == "005930"
        assert cand["freshness"] == "fresh"
        assert cand["provenance"]["git_sha"] == "abc123"

    def test_surface_single_fetch(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        snap = client.get("/api/surface").json()
        assert snap["data_status"] == "live"
        for key in ("system", "performance", "positions", "scenarios", "watchlist", "candidates"):
            assert key in snap


# --- honest-blank vs broken-blank (통점 e) ------------------------------------
class TestBlankDistinction:
    def test_honest_blank_section_has_reason_not_error(self, client, snapshot_path):
        doc = _surface_doc(watchlist={"rows": [], "blank_reason": "등록 0건(정상).", "error": None})
        write_json(snapshot_path, doc)
        wl = client.get("/api/surface").json()["watchlist"]
        assert wl["rows"] == [] and wl["error"] is None and wl["blank_reason"] == "등록 0건(정상)."

    def test_broken_blank_section_has_error(self, client, snapshot_path):
        doc = _surface_doc(positions={"rows": [], "book_source": "shadow_book",
                                      "blank_reason": None, "error": "shadow_book 손상: boom"})
        write_json(snapshot_path, doc)
        pos = client.get("/api/surface").json()["positions"]
        assert pos["error"] == "shadow_book 손상: boom" and pos["blank_reason"] is None


# --- corrupt / wrong-schema snapshot must not crash the dashboard ------------
class TestCorruptResilience:
    def test_corrupt_json_is_broken_not_500(self, client, snapshot_path):
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        snapshot_path.write_text("{ not json", encoding="utf-8")
        body = client.get("/api/surface").json()
        assert body["data_status"] == "broken"
        assert body["system"]["error"] is not None  # broken -> 섹션 error, not fabricated

    def test_wrong_schema_is_broken(self, client, snapshot_path):
        write_json(snapshot_path, {"schema_version": "surface_snapshot.v9"})
        body = client.get("/api/surface").json()
        assert body["data_status"] == "broken"


# --- alert derivation --------------------------------------------------------
def _fresh_surface_doc(**over: Any) -> dict[str, Any]:
    """``_surface_doc`` 을 **방금 생성된** 스냅샷으로(신선도 판정이 STALE 로 떨어지지 않게).

    기본 픽스처의 ``generated_at_utc`` 는 2026-06-15 고정이라 KP-4.5⑥ 신선도 판정에서는 언제나
    STALE 이다(그게 맞는 판정이다 — 그 문서는 실제로 과거다). '지금 살아 있는 봇' 상황을 재현하려면
    시각을 현재로 둬야 한다."""
    doc = _surface_doc(**over)
    doc["generated_at_utc"] = datetime.now(tz=UTC).isoformat()
    return doc


def _with_section_health(doc: dict[str, Any]) -> dict[str, Any]:
    """구획 등급 색인을 실제 producer 와 같은 규칙으로 채운다(reader 는 이 색인을 **읽기만** 한다).

    등급 판정 SSOT = ``trade.infra.surface_export._section_health`` 이고 리더가 재계산하면 두 곳이
    갈린다 — 그래서 테스트도 producer 함수를 그대로 불러 색인을 만든다(픽스처가 손으로 등급을
    지어내면 계약이 아니라 상상을 검증하게 된다)."""
    from stockbot.surface.surface_export import _section_health as producer_health

    index: dict[str, str] = {}
    for name, section in doc.items():
        if name in {"schema_version", "generated_at_utc", "producer_roots"} or not isinstance(
            section, dict
        ):
            continue
        index[name] = producer_health(section)[0]
    doc["section_health"] = index
    return doc


class TestAlerts:
    """KP-4.4: 알림은 스냅샷에서 **실제로 읽히는 필드** 1:1 대응만 만든다(없는 사실 금지)."""

    def test_no_alerts_when_clean(self, client, snapshot_path):
        write_json(snapshot_path, _fresh_surface_doc())
        assert client.get("/api/alerts").json() == []

    def test_kill_switch_alert(self, client, snapshot_path):
        doc = _fresh_surface_doc()
        doc["system"]["kill_switch_active"] = True
        doc["system"]["kill_switch_reason"] = "daily_loss_limit"
        write_json(snapshot_path, doc)
        alerts = client.get("/api/alerts").json()
        assert [a["code"] for a in alerts] == ["KILL_SWITCH_ON"]
        assert alerts[0]["detail"] == "daily_loss_limit"

    def test_stale_snapshot_raises_a_data_alert(self, client, snapshot_path):
        """봇이 멈춰 스냅샷이 낡으면 화면이 조용히 '정상'을 말하지 않는다(구 결함의 알림 축)."""
        write_json(snapshot_path, _surface_doc())  # 2026-06-15 고정 = 실제로 과거
        alerts = client.get("/api/alerts").json()
        assert [a["code"] for a in alerts] == ["DATA_STALE"]
        assert "경과" in alerts[0]["detail"]

    def test_missing_snapshot_is_offline_not_silence(self, client):
        alerts = client.get("/api/alerts").json()
        assert [a["code"] for a in alerts] == ["DATA_OFFLINE"]

    def test_broken_section_and_fallback_and_pause_are_reported(self, client, snapshot_path):
        """구획 손상·대체 소스 사용·진입 잠금 — 전부 스냅샷 실필드에서 나온다."""
        doc = _fresh_surface_doc()
        doc["system"]["entry_paused"] = True
        doc["system"]["entry_pause_reason"] = "operator:dashboard"
        doc["producer_roots"] = {"state_layer_anomaly": "state 계층 0건인데 observe 는 실데이터"}
        doc["market_flows"] = {"status": "BROKEN", "rows": [], "blank_reason": None,
                               "error": "수급 provider 실패"}
        doc["kr_earnings"] = {"rows": [{"symbol": "005930", "date": "2026-08-20",
                                        "basis": "pattern"}], "kst_date": "2026-08-05"}
        write_json(snapshot_path, _with_section_health(doc))
        alerts = client.get("/api/alerts").json()
        codes = [a["code"] for a in alerts]
        assert "STATE_LAYER_ANOMALY" in codes
        assert "SECTION_BROKEN:market_flows" in codes
        assert "FALLBACK_IN_USE:kr_earnings" in codes
        assert "ENTRY_PAUSED" in codes
        by_code = {a["code"]: a for a in alerts}
        assert by_code["SECTION_BROKEN:market_flows"]["detail"] == "수급 provider 실패"
        assert "추정" in by_code["FALLBACK_IN_USE:kr_earnings"]["detail"]
        assert by_code["STATE_LAYER_ANOMALY"]["severity"] == "critical"

    def test_alerts_are_not_fabricated_for_absent_sources(self, client, snapshot_path):
        """브로커 연결·주문 지연처럼 스냅샷에 소스가 없는 축은 만들지 않는다(원칙 A)."""
        write_json(snapshot_path, _fresh_surface_doc())
        codes = {a["code"] for a in client.get("/api/alerts").json()}
        assert not any(c.startswith("BROKER") or c.startswith("ORDER_LATENCY") for c in codes)


class TestDataFreshness:
    """KP-4.5⑥: 파일 판독 결과(data_status)와 데이터 신선도(4단)를 분리해 말한다."""

    def test_fresh_snapshot_is_live(self, client, snapshot_path):
        write_json(snapshot_path, _fresh_surface_doc())
        body = client.get("/api/surface").json()
        assert body["data_status"] == "live"
        assert body["data_freshness"]["level"] == "LIVE"
        assert body["data_freshness"]["age_minutes"] is not None

    def test_old_snapshot_is_stale_even_though_the_file_reads_fine(self, client, snapshot_path):
        """구 결함의 정본 재현: 파일이 멀쩡히 읽힌다고 데이터가 살아 있는 것이 아니다."""
        write_json(snapshot_path, _surface_doc())
        body = client.get("/api/surface").json()
        assert body["data_status"] == "live"           # 판독은 정상
        assert body["data_freshness"]["level"] == "STALE"  # 데이터는 과거
        assert body["data_freshness"]["age_minutes"] > 60

    def test_broken_section_degrades_a_fresh_snapshot(self, client, snapshot_path):
        doc = _fresh_surface_doc()
        doc["market_flows"] = {"status": "BROKEN", "rows": [], "blank_reason": None,
                               "error": "수급 provider 실패"}
        write_json(snapshot_path, _with_section_health(doc))
        fresh = client.get("/api/surface").json()["data_freshness"]
        assert fresh["level"] == "DEGRADED"
        assert fresh["broken_sections"] == ["market_flows"]

    def test_fallback_in_use_is_named_not_hidden(self, client, snapshot_path):
        doc = _fresh_surface_doc()
        doc["watchlist"]["rows"][0]["current_price"] = 70000.0
        doc["watchlist"]["rows"][0]["current_price_stale"] = True
        doc["watchlist"]["rows"][0]["current_price_age_min"] = 2500.0
        write_json(snapshot_path, doc)
        fresh = client.get("/api/surface").json()["data_freshness"]
        assert fresh["level"] == "FALLBACK"
        assert fresh["fallbacks"][0]["section"] == "watchlist"
        assert "마지막 관측값" in fresh["fallbacks"][0]["detail"]

    def test_unsupported_sections_are_listed_but_do_not_set_the_level(self, client, snapshot_path):
        """UNSUPPORTED 는 능력 사실이지 고장이 아니다 — 등급에 넣으면 상시 DEGRADED 로 굳어 신호가 죽는다."""
        doc = _fresh_surface_doc()
        doc["macro_kr"] = {"status": "NOT_CONFIGURED", "indicators": [], "derived": {},
                           "blank_reason": "BOK_API_KEY 미설정"}
        write_json(snapshot_path, _with_section_health(doc))
        fresh = client.get("/api/surface").json()["data_freshness"]
        assert fresh["level"] == "LIVE"
        assert "macro_kr" in fresh["unsupported_sections"]
        assert "macro_kr" in fresh["reason"]

    def test_missing_and_broken_snapshots_get_their_own_levels(self, client, snapshot_path):
        assert client.get("/api/surface").json()["data_freshness"]["level"] == "OFFLINE"
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        snapshot_path.write_text("{not json", encoding="utf-8")
        assert client.get("/api/surface").json()["data_freshness"]["level"] == "BROKEN"


_TOSS_LIVE_BROKER_SNAPSHOT = {
    "schema_version": "external_broker_snapshot.v1",
    "snapshot_id": "external_snapshot_0123456789abcdef01234567",
    "broker": "TOSS",
    "account_id": "toss_acct_0123456789abcdef01234567",
    "observed_at": "2026-08-14T13:01:54+00:00",
    "status": "LIVE",
    "positions": [],
    "cash": {"krw": "0", "usd": "0"},
    "totals": {
        "purchase_krw": "0", "market_krw": "0", "pnl_krw": "0",
        "pnl_rate": "0", "daily_pnl_krw": "0", "daily_pnl_rate": "0",
    },
}


class TestTossLaneOverlay:
    """Desk holds the surface lock; GET /api/surface re-reads the isolated broker file."""

    def test_live_overlay_does_not_leak_into_the_cached_surface_projection(
        self, client, dirs, snapshot_path
    ):
        """S13 ④ 락: 오버레이는 판독기가 캐시한 문서를 **제자리 변형하지 않는다**.

        ``SurfaceReader.state()`` 가 같은 파일이면 같은 섹션 객체를 재사용하므로, 오버레이가
        입력을 in-place 로 고치면 GET 한 번이 이후 모든 소비자(주석 경로·조언 사실시트)의 lane 을
        바꿔버린다. 여기서는 오버레이를 태운 뒤, **export 된 lane 을 읽는** 주석 경로가 여전히
        NOT_WIRED 를 본다는 것으로 무누출을 증명한다(누출되면 LIVE 사유가 대신 나온다).
        """
        from stockbot.shared.paths import external_broker_snapshot_path

        write_json(snapshot_path, _surface_doc(positions={
            "rows": [], "book_source": "shadow_book", "blank_reason": None, "error": None,
            "lanes": {
                "BOT_SHADOW": {"status": "SUPPORTED", "items": []},
                "MANUAL_EXTERNAL": {
                    "status": "NOT_WIRED", "items": [],
                    "blank_reason": "토스 수동포지션 snapshot이 아직 발행되지 않았습니다.",
                    "error": None,
                },
            },
        }))
        live = dict(_TOSS_LIVE_BROKER_SNAPSHOT)
        live["observed_at"] = datetime.now(UTC).isoformat()
        write_json(external_broker_snapshot_path(dirs[0]), live)

        assert client.get("/api/surface").json()[
            "positions"]["lanes"]["MANUAL_EXTERNAL"]["status"] == "LIVE"

        response = client.post(
            "/api/position/annotation",
            json={"position_id": "toss_x", "symbol": "005930", "thesis": "t"},
        )

        assert response.status_code == 404
        assert response.json()["error"].startswith("NOT_WIRED")

    def test_live_broker_file_replaces_not_wired_lane(self, client, dirs, snapshot_path):
        from stockbot.shared.paths import external_broker_snapshot_path

        write_json(snapshot_path, _surface_doc(positions={
            "rows": [], "book_source": "shadow_book", "blank_reason": None, "error": None,
            "lanes": {
                "BOT_SHADOW": {"status": "SUPPORTED", "items": []},
                "MANUAL_EXTERNAL": {
                    "status": "NOT_WIRED", "items": [],
                    "blank_reason": "토스 수동포지션 snapshot이 아직 발행되지 않았습니다.",
                    "error": None,
                },
            },
        }))
        live = dict(_TOSS_LIVE_BROKER_SNAPSHOT)
        live["observed_at"] = datetime.now(UTC).isoformat()
        write_json(external_broker_snapshot_path(dirs[0]), live)

        lane = client.get("/api/surface").json()["positions"]["lanes"]["MANUAL_EXTERNAL"]
        assert lane["status"] == "LIVE"
        assert lane["items"] == []
        assert lane["source_snapshot_id"] == _TOSS_LIVE_BROKER_SNAPSHOT["snapshot_id"]
        assert lane["cash"] == {"krw": "0", "usd": "0"}
        assert "pnl_windows" in lane

    def test_quote_poll_reprices_toss_row(self, client, dirs, snapshot_path):
        from stockbot.shared.paths import external_broker_snapshot_path, quote_poll_path

        write_json(snapshot_path, _surface_doc())
        live = dict(_TOSS_LIVE_BROKER_SNAPSHOT)
        live["observed_at"] = datetime.now(UTC).isoformat()
        live["positions"] = [{
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930", "name": "삼성전자", "market": "KR", "currency": "KRW",
            "quantity": "10", "current_price": "70000", "actual_avg_entry": "65000",
            "market_value": {"purchase_amount": "650000", "amount": "700000",
                             "amount_after_cost": "699800"},
            "profit_loss": {"amount": "50000", "amount_after_cost": "49800",
                            "rate": "0.0769", "rate_after_cost": "0.0766"},
            "daily_profit_loss": {"amount": "1000", "rate": "0.01"},
            "cost": {"commission": "200", "tax": None},
            "ownership": "MANUAL_EXTERNAL", "execution_authority": "ADVISORY_ONLY",
        }]
        write_json(external_broker_snapshot_path(dirs[0]), live)
        write_json(quote_poll_path(dirs[0]), {
            "schema_version": "quote_poll.v1",
            "quotes": {
                "KR_005930": {
                    "symbol": "005930", "market": "KR", "price": 80000,
                    "prev_close": 79000, "valid": True, "stale": False,
                    "asof_utc": datetime.now(UTC).isoformat(),
                    "session": "REGULAR", "status": "LIVE",
                    "poll_source": "HOLDING",
                },
            },
        })
        row = client.get("/api/surface").json()["positions"]["lanes"]["MANUAL_EXTERNAL"]["items"][0]
        assert row["current_price"] == "80000"
        assert str(row["_price_source"]).startswith("quote_poll")

    def test_missing_broker_file_keeps_exported_lane(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc(positions={
            "rows": [], "book_source": "shadow_book", "blank_reason": None, "error": None,
            "lanes": {
                "BOT_SHADOW": {"status": "SUPPORTED", "items": []},
                "MANUAL_EXTERNAL": {
                    "status": "LIVE",
                    "items": [{
                        "position_id": "external_pos_0123456789abcdef01234567",
                        "symbol": "005930", "ownership": "MANUAL_EXTERNAL",
                    }],
                    "blank_reason": None, "error": None,
                },
            },
        }))
        lane = client.get("/api/surface").json()["positions"]["lanes"]["MANUAL_EXTERNAL"]
        assert lane["status"] == "LIVE"
        assert lane["items"][0]["symbol"] == "005930"


class TestTossPlanReviewProjection:
    """매매복기(설계 2.21.8)는 같은 lane 에 **additive** 로 붙는다 — 기존 체결 축은 불변."""

    def _client(self, dirs, snapshot_path, tmp_path):
        state_dir, log_dir = dirs
        # 후보·일봉 근거 루트를 격리한다 — 기본값(data/observe)이면 판정이 실산출에 좌우된다.
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            observe_dir=tmp_path / "observe",
        ))

    def _seed(self, dirs, snapshot_path, tmp_path):
        from stockbot.portfolio.toss_account_ledger import upsert_toss_orders
        from stockbot.shared.paths import candidates_dir, external_broker_snapshot_path
        from tests.unit.test_trade_plan_review import _raw, _write_candidate_file

        write_json(snapshot_path, _surface_doc())
        live = dict(_TOSS_LIVE_BROKER_SNAPSHOT)
        live["observed_at"] = datetime.now(UTC).isoformat()
        write_json(external_broker_snapshot_path(dirs[0]), live)
        _write_candidate_file(
            candidates_dir(tmp_path / "observe"), market="KR", scan_mode="PREMARKET",
            trading_date="2026-08-14", symbol="005930",
            candidate_id="scan-14:005930", scan_run_id="scan-14",
        )
        upsert_toss_orders(dirs[0], [
            _raw("planned", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"),
            _raw("unplanned", "000660", "BUY", price="50000", at="2026-08-14T10:05:00+09:00"),
            _raw("unknown", "005930", "SELL", price="71000", at="2026-08-13T10:00:00+09:00"),
        ])

    def test_lane_carries_plan_review_without_touching_existing_keys(
        self, dirs, snapshot_path, tmp_path,
    ):
        self._seed(dirs, snapshot_path, tmp_path)
        client = self._client(dirs, snapshot_path, tmp_path)

        lane = client.get("/api/surface").json()["positions"]["lanes"]["MANUAL_EXTERNAL"]
        review = lane["plan_review"]

        assert review["schema_version"] == "toss_plan_review.v1"
        assert review["counts"] == {"PLANNED": 1, "UNPLANNED": 1, "UNKNOWN": 1}
        # 체결 기록 축과 같은 목록을 본다 — 두 소절의 건수가 갈리면 화면이 서로를 반박한다.
        assert review["fill_count"] == len(lane["orders"]) == 3
        assert {row["order_id"] for row in review["rows"]} == {
            row["order_id"] for row in lane["orders"]
        }
        # additive: 기존 체결·성장 축은 그대로다.
        assert lane["order_history"]["schema_version"] == "toss_order_history.v1"
        assert lane["order_history"]["growth"]["status"] in {"READY", "EMPTY", "INSUFFICIENT"}
        assert "pnl_windows" in lane and lane["usdkrw"] == lane["order_history"]["usdkrw"]

    def test_planned_row_pins_the_exact_candidate_identity(
        self, dirs, snapshot_path, tmp_path,
    ):
        self._seed(dirs, snapshot_path, tmp_path)
        client = self._client(dirs, snapshot_path, tmp_path)

        rows = client.get("/api/surface").json()[
            "positions"]["lanes"]["MANUAL_EXTERNAL"]["plan_review"]["rows"]
        planned = [row for row in rows if row["verdict"] == "PLANNED"]

        assert len(planned) == 1
        assert planned[0]["candidate_id"] == "scan-14:005930"
        assert planned[0]["scan_run_id"] == "scan-14"
        assert planned[0]["candidate_source"] == "KR_PREMARKET_2026-08-14.json"

    def test_us_fill_resolves_against_the_isolated_sibling_candidate_root(
        self, dirs, snapshot_path, tmp_path,
    ):
        """대체 root 앱은 리포의 실제 미장 후보가 아니라 형제 파티션을 읽는다.

        격리가 없으면 fixture 가 아니라 그날 실제로 스캔된 종목이 판정을 좌우한다(SC-0 동형).
        """
        from stockbot.portfolio.toss_account_ledger import upsert_toss_orders
        from stockbot.shared.paths import external_broker_snapshot_path
        from tests.unit.test_trade_plan_review import _raw, _write_candidate_file

        state_dir, _ = dirs
        write_json(snapshot_path, _surface_doc())
        live = dict(_TOSS_LIVE_BROKER_SNAPSHOT)
        live["observed_at"] = datetime.now(UTC).isoformat()
        write_json(external_broker_snapshot_path(state_dir), live)
        _write_candidate_file(
            Path(state_dir).parent / "us" / "observe" / "candidates",
            market="US", scan_mode="CLOSE", trading_date="2026-08-14", symbol="ATOM",
            candidate_id="isolated-us:ATOM", scan_run_id="isolated-us",
        )
        upsert_toss_orders(state_dir, [_raw(
            "us1", "ATOM", "BUY", price="5.59", currency="USD",
            at="2026-08-14T22:50:00+09:00",
        )])

        rows = self._client(dirs, snapshot_path, tmp_path).get("/api/surface").json()[
            "positions"]["lanes"]["MANUAL_EXTERNAL"]["plan_review"]["rows"]

        assert len(rows) == 1 and rows[0]["market"] == "US"
        assert rows[0]["session_date"] == "2026-08-14"
        assert rows[0]["verdict"] == "PLANNED"
        assert rows[0]["candidate_id"] == "isolated-us:ATOM"


# --- read-only guarantee -----------------------------------------------------
class TestReadOnly:
    @pytest.mark.parametrize(
        "path", ["/api/surface", "/api/alerts", "/api/shadow_perf", "/api/shadow", "/", "/atlas"]
    )
    def test_post_is_rejected(self, client, path):
        assert client.post(path).status_code == 405

    def test_index_has_no_trade_controls(self, client):
        html = client.get("/").text.lower()
        assert "<form" not in html
        assert 'method="post"' not in html


class TestRegimePlan:
    """DK-17: /api/regime_plan — 국면 배치 플랜 직독(ADVISORY_ONLY·부재 MISSING 정직)."""

    def _client(self, dirs, snapshot_path, learning_dir):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, learning_dir=learning_dir,
            surface_snapshot_path=snapshot_path,
        ))

    def test_missing_honest(self, dirs, snapshot_path, tmp_path):
        body = self._client(dirs, snapshot_path, tmp_path / "learning").get("/api/regime_plan").json()
        assert body["available"] is False and body["status"] == "MISSING"
        assert body["plan"] is None and body["blank_reason"]

    def test_latest_plan_surfaced_verbatim(self, dirs, snapshot_path, tmp_path):
        plan_dir = tmp_path / "learning" / "regime_plan"
        plan_dir.mkdir(parents=True)
        write_json(plan_dir / "regime_plan_2026-09-02.json", {"schema_version": "regime_plan.v1"})
        newer = {
            "schema_version": "regime_plan.v1", "status": "OK",
            "execution_authority": "ADVISORY_ONLY", "trading_date": "2026-09-03",
            "regime": {"trend_state": "bull", "volatility_state": "normal"},
            "targets": {"attack_pct": 70, "core_pct": 25, "cash_pct": 5, "stance": "x"},
        }
        write_json(plan_dir / "regime_plan_2026-09-03.json", newer)

        body = self._client(dirs, snapshot_path, tmp_path / "learning").get("/api/regime_plan").json()

        assert body["available"] is True and body["source_file"] == "regime_plan_2026-09-03.json"
        assert body["plan"] == newer  # verbatim passthrough(리더 재계산·필드 조작 0)

    def test_post_rejected(self, dirs, snapshot_path, tmp_path):
        client = self._client(dirs, snapshot_path, tmp_path / "learning")
        assert client.post("/api/regime_plan").status_code == 405


class TestShadowMeasurement:
    """SB-4 M4: /api/shadow — 2026-09-02 검수까지 소비자 0(영구 미렌더)이던 스캐너 측정 표면.

    데스크 포트폴리오 화면(pfScannerMeasureCard)이 실소비하게 배선했다 — 여기서는 라우트 계약을
    잠근다: 리포트 부재 = offline-honest(None·offline, 빈 정상 위장 금지) · 리포트 존재 = verdict
    필드 passthrough(재계산 0).
    """

    def _client(self, dirs, snapshot_path, verdict_dir):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, verdict_dir=verdict_dir, surface_snapshot_path=snapshot_path,
        ))

    def test_offline_honest_when_no_reports(self, dirs, snapshot_path, tmp_path):
        vdir = tmp_path / "verdict"
        vdir.mkdir()
        body = self._client(dirs, snapshot_path, vdir).get("/api/shadow").json()
        assert body["schema_version"] == "shadow_dashboard.v2"
        assert body["over_filter"] is None and body["tag_verdict"] is None
        assert body["performance_series"] == []
        assert body["data_status"] == {
            "over_filter": "offline", "tag_verdict": "offline", "performance_series": "offline",
        }

    def test_live_reports_surfaced(self, dirs, snapshot_path, tmp_path):
        vdir = tmp_path / "verdict"
        vdir.mkdir()
        write_json(vdir / "KR_eod_2026-08-29.json", {
            "label": "KR_eod", "accepted_hit_rate": 0.4, "universe_opportunity_rate": 0.2,
            "rejected_missed_rate": 0.1, "total_rejects": 10, "missed_rejects": 1,
            "per_gate": [{"gate": "liquidity", "is_hard": True, "blocked_count": 3,
                          "missed_count": 1, "good_count": 2,
                          "recoverable_missed_per_100_admitted": 5.0}],
            "baseline": {"universe_size": 100, "accepted_count": 5, "rejected_count": 95},
        })
        write_json(vdir / "KR_tag_verdict_2026-08-29.json", {
            "label": "KR_tag_verdict", "total_candidates": 5, "known": 5,
            "overall_hit_rate": 0.4, "candidate_dates": 1,
            "per_tag": [{"tag": "VCP_DETECTED", "n": 3, "hits": 2, "hit_rate": 0.67, "lift": 1.5}],
        })
        body = self._client(dirs, snapshot_path, vdir).get("/api/shadow").json()
        assert body["data_status"]["over_filter"] == "live"
        assert body["over_filter"]["accepted_hit_rate"] == 0.4
        assert body["over_filter"]["report_date"] == "2026-08-29"
        assert body["over_filter"]["per_gate"][0]["gate"] == "liquidity"
        assert body["tag_verdict"]["per_tag"][0]["tag"] == "VCP_DETECTED"
        assert body["performance_series"] and body["performance_series"][0]["date"] == "2026-08-29"


class TestTagEdge:
    """S12-a: /api/tag_edge — 태그 forward edge(일자 층화 CMH + BHY q) 측정 표면.

    edge 스위트는 2026-09-05 까지 **소비자 0** 이었다(생산자만 있고 표면이 없던 축). 여기서
    라우트 계약을 잠근다: 슬롯 미산출 = offline-honest(빈 표 위장 금지) · 산출 시 passthrough
    (재계산 0) · 라우트는 읽기 전용(POST 405).
    """

    def _client(self, dirs, snapshot_path, verdict_dir):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, verdict_dir=verdict_dir, surface_snapshot_path=snapshot_path,
        ))

    def test_offline_honest_when_the_slot_has_not_produced(self, dirs, snapshot_path, tmp_path):
        vdir = tmp_path / "verdict"
        vdir.mkdir()
        body = self._client(dirs, snapshot_path, vdir).get("/api/tag_edge").json()
        assert body["schema_version"] == "tag_edge.v1"
        assert body["data_status"] == "offline"
        assert body["report"] is None and body["blank_reason"]

    def test_live_edge_report_surfaced(self, dirs, snapshot_path, tmp_path):
        vdir = tmp_path / "verdict"
        vdir.mkdir()
        write_json(vdir / "KR_edge_2026-09-04.json", {
            "label": "KR_tag_verdict_edge_suite",
            "generated_from": {"pairs": 478, "days": 8},
            "tag_edges": {
                "label": "per-stock tag edge", "fdr_method": "bhy", "fdr_level": 0.1,
                "n_tags": 89, "n_tags_in_fdr_family": 57, "n_significant": 1,
                "git_shas": ["2dc05263"], "caveats": ["screening only"],
                "rows": [{
                    "tag": "VOLUME_MONEY_SURGE_DETECTED", "family": "volume", "n_days": 8,
                    "n_informative": 8, "treat_n": 53, "treat_hits": 28, "control_n": 425,
                    "control_hits": 113, "edge": 0.2594, "odds_ratio_mh": 2.6,
                    "p_value": 0.00012, "q_value": 0.0317, "significant": True,
                    "all_days_zero_treatment": False,
                }],
            },
        })
        body = self._client(dirs, snapshot_path, vdir).get("/api/tag_edge").json()
        assert body["data_status"] == "live" and body["blank_reason"] is None
        assert body["report"]["report_date"] == "2026-09-04"
        edges = body["report"]["tag_edges"]
        assert edges["n_significant"] == 1 and edges["n_tags"] == 89
        assert edges["rows"][0]["tag"] == "VOLUME_MONEY_SURGE_DETECTED"
        assert edges["rows"][0]["q_value"] == 0.0317

    def test_post_rejected(self, dirs, snapshot_path, tmp_path):
        vdir = tmp_path / "verdict"
        vdir.mkdir()
        client = self._client(dirs, snapshot_path, vdir)
        assert client.post("/api/tag_edge").status_code == 405


class TestImprovement:
    """P1-4b: /api/improvement — improvement_loop promotion 기록(offline 기본, live 시 latest+history)."""

    def _client(self, tmp_path, improvement_dir):
        state_dir, log_dir = tmp_path / "s", tmp_path / "l"
        state_dir.mkdir()
        log_dir.mkdir()
        return TestClient(create_app(
            state_dir, log_dir, improvement_dir=improvement_dir,
            surface_snapshot_path=tmp_path / "observe" / _SNAPSHOT_NAME,
        ))

    def test_offline_when_no_records(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        body = self._client(tmp_path, improvement_dir).get("/api/improvement").json()
        assert body["data_status"] == "offline"
        assert body["latest"] is None

    def test_live_record_surfaced(self, tmp_path):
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
            "aibrain_trial_contract_hint": [{
                "trial_id": "improve-tag-VCP_DETECTED",
                "start": "2026-06-12T00:00:00+00:00",
                "sample_floor": 30,
                "success_metric": "net lift positive",
                "rollback_trigger": "net lift negative",
            }],
        }
        write_json(improvement_dir / "promotion_record_20260612T000000Z.json", rec)
        body = self._client(tmp_path, improvement_dir).get("/api/improvement").json()
        assert body["data_status"] == "live"
        assert body["latest"]["label"] == "improve-2026-06-12"

    def test_decision_requires_token_and_persists_trial_only_approval(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        rec = {
            "label": "improve", "generated_at_utc": "2026-06-12T00:00:00+00:00",
            "selection_mode": "held_out", "f2_caveat_applies": False,
            "insufficient_evidence": False,
            "promoted": [{"config_name": "tag:VCP_DETECTED", "promoted": True}],
            "not_promoted": [],
            "aibrain_trial_contract_hint": [{
                "trial_id": "improve-tag-VCP_DETECTED", "start": "2026-06-12T00:00:00+00:00",
                "sample_floor": 30, "success_metric": "net lift positive",
                "rollback_trigger": "net lift negative",
            }],
        }
        write_json(improvement_dir / "KR_improvement_2026-06-12.json", rec)
        client = self._client(tmp_path, improvement_dir)
        state = client.get("/api/improvement").json()
        body = {
            "source_file": state["latest"]["source_file"],
            "source_sha256": state["latest"]["source_sha256"],
            "config_name": "tag:VCP_DETECTED", "action": "APPROVE",
            "reason": "추가 shadow trial 승인", "edits": {"sample_floor": 40},
        }

        assert client.post("/api/improvement/decision", json=body).status_code == 403
        response = client.post(
            "/api/improvement/decision", json=body,
            headers={"X-Stockbot-Decision-Token": state["decision_token"]},
        )

        assert response.status_code == 200
        decision = response.json()["decision"]
        assert decision["status"] == "APPROVED_FOR_TRIAL"
        assert decision["trial_contract"]["sample_floor"] == 40
        assert decision["applies_strategy_change"] is False
        refreshed = client.get("/api/improvement").json()
        assert refreshed["decisions"][0]["decision_id"] == decision["decision_id"]

    def test_post_rejected(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        assert self._client(tmp_path, improvement_dir).post("/api/improvement").status_code == 405


class TestCohort:
    """W6-S5: /api/cohort — EOD cohort 리포트 축별 net-R(offline 기본, v2=live·구버전=broken)."""

    def test_offline_when_no_report(self, client):
        body = client.get("/api/cohort").json()
        assert body["data_status"] == "offline"
        assert body["available"] is False

    def test_live_v2_report(self, dirs, client):
        from stockbot.learning.exit_attribution.cohort_report import COHORT_REPORT_VERSION

        _, log_dir = dirs
        part = log_dir / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        write_json(part / "cohort_report_2026-07-17.json", {
            "generator": "cohort_report", "version": COHORT_REPORT_VERSION,
            "mode": "counterfactual", "asof_session": "2026-07-17",
            "created_at": "2026-07-17T09:00:00+00:00",
            "summary": {"total_trades": 3, "closed_trades": 3, "eligible_trades": 3, "cohort_count": 1},
            "cohorts": [{"setup_archetype": "ORB", "n": 3, "win_rate": 0.33, "expectancy_r": 0.1,
                         "net_r_total": 0.3, "ranking_key_basis": "raw(보정무효)"}],
            "grade_cohorts": [], "situation_cohorts": [], "regime_side_cohorts": [],
            "situation_regime_cohorts": [],
        })
        body = client.get("/api/cohort").json()
        assert body["data_status"] == "live"
        assert body["axes"]["setup"][0]["label"] == "ORB"

    def test_post_rejected(self, client):
        assert client.post("/api/cohort").status_code == 405


# ── KP-4.3 성과 심화 (/api/shadow_perf 의 비용 분해·종목 기여·비율) ─────────────────────
class TestShadowPerfDepth:
    """포트폴리오 화면의 심화 성과 블록이 라우트를 통해 실제로 나오는지 — 화면 소비 키 계약.

    reader 단위 검증은 tests/unit/test_shadow_perf_reader.py 가 하고, 여기서는 **라우트 payload 에
    키가 존재하고 offline 에서도 뼈대가 유지되는지**(화면 형상 drift 방지)를 잠근다.
    """

    def _closed_trade(self, log_dir: Path) -> None:
        """반사실 라이프사이클을 실제로 돌려 청산 1건을 남긴다(픽스처 날조 대신 producer 경유)."""
        from datetime import UTC, datetime

        from stockbot.app.runtime.shadow_lifecycle import ShadowBook
        from stockbot.shared.contracts.candidate_schema import (
            CandidateItem,
            EngineFamilyScores,
            KeyLevels,
        )
        from stockbot.shared.contracts.feed_models import PriceSnapshot

        part = log_dir / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        book = ShadowBook(part, run_id="counterfactual-20260626010000-ab12", max_stop_pct_swing=0.49)
        cand = CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=("SWING_BREAKOUT",),
            key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
            activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=70000.0,
        )
        now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
        ts = "2026-06-26T01:00:00+00:00"
        book.consider_entry(cand, PriceSnapshot(symbol="005930", ts_iso=ts, price=72000.0),
                            would_trigger=True, now=now)
        book.consider_manage("005930", PriceSnapshot(symbol="005930", ts_iso=ts, price=69000.0),
                             now=now)

    def test_offline_keeps_the_depth_skeleton(self, client):
        body = client.get("/api/shadow_perf").json()
        assert body["available"] is False
        assert body["by_symbol"] == []
        assert body["cost_breakdown"]["rows"] == []
        assert body["cost_breakdown"]["blank_reason"]           # 0 원이 아니라 사유
        assert body["risk_ratios"]["n"] == 0
        assert body["risk_ratios"]["deflated_sharpe"] is None
        assert body["risk_ratios"]["deflated_sharpe_blank_reason"]

    def test_closed_trade_surfaces_costs_symbols_and_ratios(self, dirs, client):
        _, log_dir = dirs
        self._closed_trade(log_dir)
        body = client.get("/api/shadow_perf").json()
        assert body["available"] is True
        cb = body["cost_breakdown"]
        assert cb["complete"] is True and cb["identity_ok"] is True
        assert cb["cost_total_krw"] > 0.0
        assert cb["slippage_krw"] is None and cb["slippage_blank_reason"]
        rows = body["by_symbol"]
        assert [r["symbol"] for r in rows] == ["005930"]
        assert rows[0]["contribution_krw"] == rows[0]["total_net_krw"]
        rr = body["risk_ratios"]
        assert rr["n"] == 1 and rr["thin_sample"] is True and rr["basis"] == "PER_TRADE_R"
        assert rr["calmar_r"] is not None


# ── KP-4.2 운용 계기판 (/api/portfolio) ────────────────────────────────────────────────
def _equity_ledger_doc() -> dict[str, Any]:
    """실물 원장(``data/learning/equity_curve/counterfactual.json``) 형상 그대로의 3일 픽스처.

    값은 검산이 쉬운 숫자로 고정했다: 기초 1,000만 · 8/1 고점(1,005만) · 8/2 저점(990만) · 8/3 1,000만.
    항등식(기초 + 실현 + 미실현 = 자본)이 매 행에서 성립한다 — 이 항등식이 깨지면 reader 의
    ``identity_ok`` 가 False 를 내야 한다(그 경로는 별도 테스트).
    """
    def day(date: str, realized: float, unrealized: float, cost: float, count: int) -> dict:
        return {
            "date": date, "mode": "counterfactual", "basis": "MARK_TO_MARKET_EQUITY",
            "equity_krw": 10_000_000.0 + realized + unrealized,
            "equity_base_krw": 10_000_000.0,
            "realized_net_total_krw": realized,
            "open_positions_value_krw": cost + unrealized,
            "unrealized_pnl_krw": unrealized,
            "cost_basis_krw": cost,
            "position_count": count, "unmarked_position_count": 0,
            "mark_asof": f"{date}T06:00:00+00:00", "intraday": False,
            "recorded_at_utc": f"{date}T06:30:00+00:00",
        }

    return {
        "schema": "equity_curve.v1", "mode": "counterfactual",
        "basis": "MARK_TO_MARKET_EQUITY", "updated_at_utc": "2026-08-03T06:30:00+00:00",
        "days": {
            "2026-08-01": day("2026-08-01", 0.0, 50_000.0, 1_000_000.0, 1),
            "2026-08-02": day("2026-08-02", -100_000.0, 0.0, 0.0, 0),
            "2026-08-03": day("2026-08-03", -100_000.0, 100_000.0, 1_000_000.0, 1),
        },
    }


def _position_row(symbol: str, *, qty: int, entry: float, current: float | None) -> dict[str, Any]:
    """표면 스냅샷 positions.rows 1행(생산자 ``_position_view_dict`` 형상의 소비 필드만)."""
    return {
        "trade_id": f"counterfactual-{symbol}", "symbol": symbol,
        "entry_price": entry, "actual_avg_entry": entry, "current_price": current,
        "qty_open": qty, "qty_initial": qty, "strategy_id": "S04_swing_breakout",
        "ownership": "BOT_SHADOW", "execution_authority": "SHADOW_ONLY",
    }


class TestPortfolioRoute:
    """KP-4.2: 자본곡선 원장 + 표면 보유행 → NAV·성분분해·집중도(재계산 0·결손 정직)."""

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        # KP-5c: 리뷰 카드가 SC-2 스크린 스냅샷을 읽으므로 observe 루트도 **격리**한다 —
        # 기본값(data/observe)이면 테스트가 실데이터에 의존한다.
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=Path(curve_path).parents[2] / "observe",
        ))

    def test_missing_ledger_is_missing_not_zero(self, dirs, snapshot_path, curve_path):
        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

        assert body["status"] == "MISSING" and body["available"] is False
        assert body["error"] is None and body["blank_reason"]
        # 0 으로 강등하지 않는다 — 값은 None, 사유는 문자열.
        assert body["nav"]["equity_krw"] is None and body["nav"]["total_pnl_krw"] is None
        assert body["curve"]["points"] == [] and body["curve"]["blank_reason"]
        assert body["nav_bridge"]["rows"] == [] and body["nav_bridge"]["blank_reason"]

    def test_broken_ledger_is_broken_not_crash(self, dirs, snapshot_path, curve_path):
        curve_path.parent.mkdir(parents=True, exist_ok=True)
        curve_path.write_text("{corrupt", encoding="utf-8")

        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

        assert body["status"] == "BROKEN" and body["available"] is False
        assert body["error"] and body["curve"]["points"] == []

    def test_live_ledger_projects_nav_curve_and_bridge(self, dirs, snapshot_path, curve_path):
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=110_000.0)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
            "as_of": "2026-08-03T06:31:00+00:00",
        }
        write_json(snapshot_path, doc)

        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()
        nav, curve = body["nav"], body["curve"]

        assert body["status"] == "LIVE" and body["available"] is True
        assert body["basis"] == "MARK_TO_MARKET_EQUITY"
        # 최신 행 = 8/3(1,000만). 총손익 0 · 보유 110만 · 현금성 890만 · 노출 11%.
        assert nav["date"] == "2026-08-03" and nav["equity_krw"] == 10_000_000.0
        assert nav["total_pnl_krw"] == 0.0 and nav["total_return_pct"] == 0.0
        assert nav["open_positions_value_krw"] == 1_100_000.0
        assert nav["cash_krw"] == 8_900_000.0 and nav["exposure_pct"] == 11.0
        assert nav["identity_ok"] is True
        # 드로다운은 8/1 고점(1,005만) 대비 — 원장 자체 고점이지 book HWM 이 아니다.
        assert nav["curve_peak_equity_krw"] == 10_050_000.0
        assert nav["curve_peak_date"] == "2026-08-01"
        assert nav["drawdown_from_curve_peak_pct"] == pytest.approx(-0.4975, abs=1e-4)
        assert curve["max_drawdown_pct"] == pytest.approx(-1.4925, abs=1e-4)
        assert [p["date"] for p in curve["points"]] == ["2026-08-01", "2026-08-02", "2026-08-03"]
        assert curve["points"][1]["drawdown_pct"] == pytest.approx(-1.4925, abs=1e-4)
        # 성분분해 = 기초 → 실현 → 미실현 → 기말(입출금 축 없음 — 0 행을 만들지 않는다).
        bridge = [(r["label"], r["amount_krw"], r["kind"]) for r in body["nav_bridge"]["rows"]]
        assert [k for _, _, k in bridge] == ["OPENING", "DELTA", "DELTA", "CLOSING"]
        assert [v for _, v, _ in bridge] == [10_000_000.0, -100_000.0, 100_000.0, 10_000_000.0]
        assert "입출금" in body["nav_bridge"]["note"]

    def test_sample_gate_matches_the_race_board_promotion_threshold(
        self, dirs, snapshot_path, curve_path,
    ):
        """표본 하한은 레이스 보드 MTM 승격 게이트와 **같은 상수**여야 한다(임계 이원화 금지)."""
        from stockbot.analysis.benchmark_race import MIN_MARK_TO_MARKET_DAYS

        write_json(curve_path, _equity_ledger_doc())
        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

        assert body["curve"]["min_days_for_full_basis"] == MIN_MARK_TO_MARKET_DAYS
        assert body["curve"]["n_days"] == 3
        assert body["curve"]["accumulating"] is (MIN_MARK_TO_MARKET_DAYS > 3)

    def test_concentration_weights_hhi_and_effective_positions(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [
                _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
                _position_row("000660", qty=5, entry=50_000.0, current=60_000.0),
            ],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        conc = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["concentration"]
        rows = {r["symbol"]: r for r in conc["rows"]}

        # 평가액 110만 + 30만 = 140만. 자본 비중은 자본(1,000만) 기준, HHI 는 투자분 기준.
        assert conc["market_value_total_krw"] == 1_400_000.0
        assert rows["005930"]["market_value_krw"] == 1_100_000.0
        assert rows["005930"]["weight_pct"] == 11.0
        assert rows["005930"]["invested_weight_pct"] == pytest.approx(78.5714, abs=1e-3)
        assert rows["000660"]["weight_pct"] == 3.0
        assert conc["top1_weight_pct"] == 11.0 and conc["top3_weight_pct"] == 14.0
        assert conc["hhi"] == pytest.approx(0.6633, abs=1e-3)
        assert conc["hhi_basis"] == "INVESTED"
        assert conc["effective_positions"] == pytest.approx(1.51, abs=0.01)
        # 스냅샷 합계(140만) vs 원장 보유가치(110만) 괴리를 숨기지 않는다.
        assert conc["value_divergence_pct"] == pytest.approx(27.2727, abs=1e-3)
        assert any("stale" in note for note in conc["notes"])

    def test_single_position_is_hhi_one_and_one_effective_position(
        self, dirs, snapshot_path, curve_path,
    ):
        """보유 1건이면 HHI=1·유효 1종목 — 소표본을 무의미하게 왜곡하지 않고 정의 그대로 낸다."""
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=110_000.0)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        conc = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["concentration"]

        assert conc["hhi"] == 1.0 and conc["effective_positions"] == 1.0
        assert conc["rows"][0]["invested_weight_pct"] == 100.0
        assert conc["value_divergence_pct"] == 0.0 and conc["notes"] == []

    def test_empty_positions_keep_the_curve_and_state_the_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [], "book_source": "shadow_book", "error": None,
            "blank_reason": "관리 중 포지션 0건(정상 — 진입 전/청산 완료).",
        }
        write_json(snapshot_path, doc)

        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()
        conc = body["concentration"]

        assert body["status"] == "LIVE" and body["nav"]["equity_krw"] == 10_000_000.0
        assert conc["rows"] == [] and conc["position_count"] == 0
        assert conc["hhi"] is None and conc["effective_positions"] is None
        assert conc["blank_reason"] and conc["error"] is None
        # 원장은 보유 1건이라고 말한다 — 두 소스의 불일치를 note 로 드러낸다.
        assert any("스냅샷" in note for note in conc["notes"])

    def test_unmarked_position_is_valued_at_cost_and_labelled(
        self, dirs, snapshot_path, curve_path,
    ):
        """현재가 관측이 없으면 취득가로 평가하되 그 사실을 각인한다(마크가 있는 척 금지)."""
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=None)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        conc = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["concentration"]

        assert conc["rows"][0]["price_basis"] == "COST"
        assert conc["rows"][0]["market_value_krw"] == 1_000_000.0
        assert conc["unpriced_count"] == 0

    def test_offline_snapshot_still_serves_the_ledger(self, dirs, snapshot_path, curve_path):
        """봇 export 가 없어도 자본곡선은 보인다 — 스냅샷 결손은 집중도 사유로만 나타난다."""
        write_json(curve_path, _equity_ledger_doc())

        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

        assert body["status"] == "LIVE" and body["nav"]["equity_krw"] == 10_000_000.0
        assert body["snapshot"]["data_status"] == "offline"
        assert body["snapshot"]["book_peak_equity_krw"] is None
        assert body["nav"]["drawdown_from_book_peak_pct"] is None
        assert body["concentration"]["rows"] == [] and body["concentration"]["blank_reason"]

    def test_reader_consumes_the_producer_output_verbatim(self, dirs, snapshot_path, curve_path):
        """producer(``trade.learn.measurement.equity_curve``)가 실제로 쓴 파일을 그대로 읽는다.

        픽스처가 아니라 생산자 writer 로 만든 원장을 소비해 producer→consumer 계약을 고정한다
        (§3-O: 생산자만 만들고 소비 배선이 끊기는 클래스의 회귀 방지).
        """
        from stockbot.portfolio.equity_curve import (
            BASIS_MARK_TO_MARKET_EQUITY,
            EquityPoint,
            write_equity_curve,
        )

        point = EquityPoint(
            date="2026-08-03", mode="counterfactual", basis=BASIS_MARK_TO_MARKET_EQUITY,
            equity_krw=10_000_000.0, equity_base_krw=10_000_000.0,
            realized_net_total_krw=-100_000.0, open_positions_value_krw=1_100_000.0,
            unrealized_pnl_krw=100_000.0, cost_basis_krw=1_000_000.0,
            position_count=1, unmarked_position_count=0,
            mark_asof="2026-08-03T06:00:00+00:00", intraday=True,
            recorded_at_utc="2026-08-03T06:30:00+00:00",
        )
        curve_path.parent.mkdir(parents=True, exist_ok=True)
        write_equity_curve(curve_path, (point,), mode="counterfactual")

        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

        assert body["status"] == "LIVE"
        assert body["basis"] == BASIS_MARK_TO_MARKET_EQUITY
        assert body["nav"]["equity_krw"] == 10_000_000.0 and body["nav"]["intraday"] is True
        assert body["curve"]["n_days"] == 1

    def test_book_peak_drives_the_second_drawdown_axis(self, dirs, snapshot_path, curve_path):
        """표면 ``performance.peak_equity_krw``(book HWM)는 두 번째 낙폭 축으로 실제 소비된다."""
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["performance"] = {**doc["performance"], "peak_equity_krw": 12_500_000.0}
        write_json(snapshot_path, doc)

        body = self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

        assert body["snapshot"]["book_peak_equity_krw"] == 12_500_000.0
        assert body["nav"]["book_peak_equity_krw"] == 12_500_000.0
        assert body["nav"]["drawdown_from_book_peak_pct"] == -20.0

    def test_post_rejected(self, dirs, snapshot_path, curve_path):
        assert self._client(dirs, snapshot_path, curve_path).post(
            "/api/portfolio").status_code == 405


# ── KP-3a 드리프트 4열 + 정합 센서 + 집중도 원장 직소비 ────────────────────────────────
def _book_doc(*positions: tuple[str, float, int, float | None], realized: float) -> dict[str, Any]:
    """``shadow_book.json`` 형상(``shadow_lifecycle._serialize_position`` 산출 계약의 소비 필드).

    positions 원소 = ``(symbol, entry_price, qty_open, last_seen_price | None)``.
    """
    return {
        "version": 1,
        "positions": {
            f"{symbol}|S04_swing_breakout": {
                "position": {"symbol": symbol, "entry_price": entry, "qty_open": qty},
                "last_seen_price": mark,
            }
            for symbol, entry, qty, mark in positions
        },
        "equity": {"realized_net_total_krw": realized},
    }


def _targets_doc(*weights: tuple[str, float], revision: int = 1) -> dict[str, Any]:
    """KP-2b 계약 타입으로 만든 목표 스냅샷 dict(화면이 읽을 실제 형상 — 손으로 짜지 않는다)."""
    from stockbot.shared.contracts.portfolio_ledger import (
        PortfolioAdmission,
        PortfolioTarget,
        PortfolioTargetSet,
    )

    admission = PortfolioAdmission(
        source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
        analysis_revision="rev-2026-08-03T01:00:00Z",
    )
    return PortfolioTargetSet(
        revision=revision, asof_utc="2026-08-03T02:00:00+00:00", mode="counterfactual",
        targets=tuple(
            PortfolioTarget(
                symbol=symbol, sleeve="CORE", target_weight_frac=weight, admission=admission,
                added_date="2026-08-03", reason_codes=("core_accumulation",),
            )
            for symbol, weight in weights
        ),
    ).to_dict()


def _ledger_doc_with_weights() -> dict[str, Any]:
    """KP-2b 이후 행 = ``position_weights`` 를 들고 있는 원장(사다리 ① 단을 태우는 픽스처)."""
    doc = _equity_ledger_doc()
    doc["days"]["2026-08-03"]["position_weights"] = [["005930", 1_100_000.0, 0.11]]
    return doc


class TestPortfolioDriftAndReconcile:
    """KP-3a: 목표 원장(스냅샷+저널) 직독 → 드리프트 4열·정합 센서·집중도 분자 재배선.

    러너 off 에서도 성립해야 한다 — 모든 소스가 파일이고 이 reader 는 아무것도 쓰지 않는다.
    """

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        # KP-5c: 리뷰 카드가 SC-2 스크린 스냅샷을 읽으므로 observe 루트도 **격리**한다 —
        # 기본값(data/observe)이면 테스트가 실데이터에 의존한다.
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=Path(curve_path).parents[2] / "observe",
        ))

    def _partition(self, dirs) -> Path:
        _state_dir, log_dir = dirs
        part = Path(log_dir) / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        return part

    def _body(self, dirs, snapshot_path, curve_path):
        return self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

    # ---------------------------------------------------------------- 목표 결손·손상 정직
    def test_missing_targets_say_waiting_for_admission_not_an_empty_table(
        self, dirs, snapshot_path, curve_path,
    ):
        """목표 미설정은 정상 초기 상태다 — 표를 숨기지 말고 왜 비었는지 말한다."""
        write_json(curve_path, _equity_ledger_doc())

        body = self._body(dirs, snapshot_path, curve_path)
        drift = body["drift"]

        assert drift["status"] == "MISSING" and drift["rows"] == []
        assert "편입 대기" in drift["blank_reason"] and drift["error"] is None
        # 목표도 저널도 없다 = 정합은 MATCH(아무것도 안 한 상태를 결함으로 울리지 않는다).
        assert body["targets_reconcile"]["status"] == "MATCH"
        assert body["targets_reconcile"]["targets_status"] == "MISSING"

    def test_a_corrupt_target_ledger_is_never_downgraded_to_no_targets(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        (self._partition(dirs) / "portfolio_targets.json").write_text("{corrupt", encoding="utf-8")

        body = self._body(dirs, snapshot_path, curve_path)

        assert body["drift"]["status"] == "UNREADABLE"
        assert body["drift"]["error"] and "손상" in body["drift"]["error"]
        # 손상은 판정 불가지 "이상 없음"이 아니다.
        assert body["targets_reconcile"]["status"] == "UNKNOWN"

    def test_capital_unknown_states_the_reason_instead_of_a_zero_weight_table(
        self, dirs, snapshot_path, curve_path,
    ):
        """목표는 있는데 자본곡선 원장이 없다 = 비중 분모 부재 — 0% 표를 그리지 않는다."""
        write_json(self._partition(dirs) / "portfolio_targets.json", _targets_doc(("005930", 0.04)))

        drift = self._body(dirs, snapshot_path, curve_path)["drift"]

        assert drift["status"] == "PRESENT" and drift["rows"] == []
        assert "총자본을 알 수 없어" in drift["blank_reason"]
        assert drift["equity_krw"] is None

    # ---------------------------------------------------------------- 드리프트 4열
    def test_drift_projects_the_desk_four_column_standard_from_real_ledgers(
        self, dirs, snapshot_path, curve_path,
    ):
        """목표 스냅샷 + book(실보유) + 자본곡선 → 목표% | 현재% | 드리프트 | 상태."""
        write_json(curve_path, _equity_ledger_doc())
        part = self._partition(dirs)
        write_json(part / "portfolio_targets.json", _targets_doc(("005930", 0.04), ("000660", 0.06)))
        write_json(
            part / "shadow_book.json",
            _book_doc(("005930", 100_000.0, 10, 110_000.0), realized=-100_000.0),
        )

        drift = self._body(dirs, snapshot_path, curve_path)["drift"]
        rows = {r["symbol"]: r for r in drift["rows"]}

        assert drift["status"] == "PRESENT" and drift["revision"] == 1
        assert drift["equity_krw"] == 10_000_000.0
        assert drift["holdings_source"] == "SHADOW_BOOK_INMEMORY"
        assert drift["band"] == {"abs_pp": 5.0, "rel_frac": 0.25}
        # 보유 110만 / 자본 1,000만 = 11% vs 목표 4% → +7%p, 상대밴드 1%p 초과.
        held = rows["005930"]
        assert held["target_frac"] == 0.04 and held["current_frac"] == 0.11
        assert held["drift_pp"] == pytest.approx(7.0) and held["band_pp"] == pytest.approx(1.0)
        assert held["status"] == "BAND_EXCEEDED" and held["exceeds_band"] is True
        assert held["sleeve"] == "CORE"
        # 목표만 있고 한 주도 없는 종목 = 최대 언더웨이트(적립 루프의 1순위) — 표에서 사라지면 안 된다.
        not_held = rows["000660"]
        assert not_held["status"] == "NOT_HELD" and not_held["current_frac"] == 0.0
        assert not_held["drift_pp"] == pytest.approx(-6.0) and not_held["exceeds_band"] is True
        assert drift["summary"]["band_exceeded"] == 2 and drift["summary"]["not_held"] == 1

    def test_a_holding_without_a_target_is_shown_as_untargeted(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        part = self._partition(dirs)
        write_json(part / "portfolio_targets.json", _targets_doc(("005930", 0.04)))
        write_json(
            part / "shadow_book.json",
            _book_doc(("035720", 50_000.0, 4, 60_000.0), realized=-100_000.0),
        )

        rows = {r["symbol"]: r for r in self._body(dirs, snapshot_path, curve_path)["drift"]["rows"]}

        assert rows["035720"]["status"] == "UNTARGETED" and rows["035720"]["sleeve"] is None
        assert rows["005930"]["status"] == "NOT_HELD"

    # ---------------------------------------------------------------- 정합 센서(라우트 관통)
    def test_the_reconcile_sensor_surfaces_a_snapshot_that_lags_the_journal(
        self, dirs, snapshot_path, curve_path,
    ):
        """저널(SSOT)에 편입 사건이 있는데 스냅샷에 없다 — 화면이 그 사실을 말해야 한다."""
        from stockbot.shared.contracts.portfolio_ledger import (
            EVENT_TARGET_ADD,
            PortfolioAdmission,
            PortfolioLedgerEvent,
            append_ledger_event,
        )

        write_json(curve_path, _equity_ledger_doc())
        _state_dir, log_dir = dirs
        write_json(self._partition(dirs) / "portfolio_targets.json", _targets_doc(("005930", 0.04)))
        append_ledger_event(
            PortfolioLedgerEvent(
                kind=EVENT_TARGET_ADD, symbol="005930", mode="counterfactual", revision=1,
                asof_utc="2026-08-03T02:00:00+00:00", reason_codes=("core_accumulation",),
                weight_after_frac=0.04,
                admission=PortfolioAdmission(
                    source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
                    analysis_revision="rev-1",
                ),
            ),
            ledger_dir=log_dir,
        )
        append_ledger_event(
            PortfolioLedgerEvent(
                kind=EVENT_TARGET_ADD, symbol="000660", mode="counterfactual", revision=2,
                asof_utc="2026-08-03T03:00:00+00:00", reason_codes=("core_accumulation",),
                weight_after_frac=0.04,
                admission=PortfolioAdmission(
                    source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
                    analysis_revision="rev-2",
                ),
            ),
            ledger_dir=log_dir,
        )

        sensor = self._body(dirs, snapshot_path, curve_path)["targets_reconcile"]

        assert sensor["status"] == "GAP"
        assert sensor["missing_from_snapshot"] == ["000660"]
        assert sensor["snapshot_revision"] == 1 and sensor["journal_max_revision"] == 2
        assert "따라오지 않았다" in sensor["note"]

    # ---------------------------------------------------------------- 집중도 분자 3단 사다리
    def test_concentration_prefers_the_persisted_decomposition_over_the_snapshot(
        self, dirs, snapshot_path, curve_path,
    ):
        """사다리 ①: 원장 최신행의 ``position_weights`` 가 있으면 그것이 분자다(재계산 0)."""
        write_json(curve_path, _ledger_doc_with_weights())
        doc = _surface_doc()
        doc["positions"] = {
            # 스냅샷은 다른 종목을 말한다 — 어느 쪽이 이겼는지 확인하기 위한 대조군.
            "rows": [_position_row("035720", qty=1, entry=1_000.0, current=1_000.0)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        conc = self._body(dirs, snapshot_path, curve_path)["concentration"]

        assert conc["source"] == "EQUITY_LEDGER_ROW"
        assert [r["symbol"] for r in conc["rows"]] == ["005930"]
        assert conc["rows"][0]["market_value_krw"] == 1_100_000.0
        assert conc["rows"][0]["weight_pct"] == 11.0
        # 스냅샷 합계는 별도로 남고 괴리 진단도 그대로 산다(조용한 불일치 금지).
        assert conc["snapshot_value_total_krw"] == 1_000.0
        assert conc["value_divergence_pct"] == pytest.approx(-99.909, abs=1e-2)

    def test_concentration_computes_from_the_book_when_the_row_predates_the_field(
        self, dirs, snapshot_path, curve_path,
    ):
        """사다리 ②: 구 행(분해 필드 부재)이면 producer 함수쌍으로 book 에서 즉석 산출한다."""
        write_json(curve_path, _equity_ledger_doc())     # position_weights 없는 구 행
        write_json(
            self._partition(dirs) / "shadow_book.json",
            _book_doc(("005930", 100_000.0, 10, 110_000.0), realized=-100_000.0),
        )

        conc = self._body(dirs, snapshot_path, curve_path)["concentration"]

        assert conc["source"] == "SHADOW_BOOK_INMEMORY"
        assert conc["equity_krw"] == 10_000_000.0
        row = conc["rows"][0]
        assert row["symbol"] == "005930" and row["market_value_krw"] == 1_100_000.0
        # 표면 export 가 없어도 수량·단가를 book 이 알고 있다 — 빈칸으로 남기지 않는다.
        assert row["quantity"] == 10 and row["price_krw"] == 110_000.0
        assert row["price_basis"] == "MARK"
        assert any("인메모리" in note for note in conc["notes"])

    def test_concentration_falls_back_to_the_snapshot_and_says_why(
        self, dirs, snapshot_path, curve_path,
    ):
        """사다리 ③: 구 행 + book 부재 = 표면 스냅샷이 분자다 — 그 사실을 라벨로 남긴다."""
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=110_000.0)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        conc = self._body(dirs, snapshot_path, curve_path)["concentration"]

        assert conc["source"] == "SURFACE_SNAPSHOT"
        assert conc["rows"][0]["market_value_krw"] == 1_100_000.0
        assert conc["value_divergence_pct"] == 0.0

    def test_the_book_valuation_matches_the_producer_fallback_for_unmarked_holdings(
        self, dirs, snapshot_path, curve_path,
    ):
        """마크가 없으면 취득가 평가 — producer 의 ``last_seen→entry`` 규약과 **같은 값**."""
        write_json(curve_path, _equity_ledger_doc())
        write_json(
            self._partition(dirs) / "shadow_book.json",
            _book_doc(("005930", 100_000.0, 10, None), realized=-100_000.0),
        )

        conc = self._body(dirs, snapshot_path, curve_path)["concentration"]
        row = conc["rows"][0]

        assert conc["source"] == "SHADOW_BOOK_INMEMORY"
        assert row["market_value_krw"] == 1_000_000.0 and row["price_basis"] == "COST"
        assert row["price_krw"] == 100_000.0

    def test_drift_and_concentration_never_disagree_about_a_holding(
        self, dirs, snapshot_path, curve_path,
    ):
        """두 카드가 다른 사다리 단을 밟으면 같은 화면에 두 개의 비중이 뜬다 — 같은 객체를 쓴다."""
        write_json(curve_path, _equity_ledger_doc())
        part = self._partition(dirs)
        write_json(part / "portfolio_targets.json", _targets_doc(("005930", 0.04)))
        write_json(
            part / "shadow_book.json",
            _book_doc(("005930", 100_000.0, 10, 110_000.0), realized=-100_000.0),
        )
        doc = _surface_doc()
        doc["positions"] = {   # 스냅샷은 stale 한 다른 값을 말한다
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=200_000.0)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        body = self._body(dirs, snapshot_path, curve_path)
        drift_row = body["drift"]["rows"][0]
        conc_row = body["concentration"]["rows"][0]

        assert body["drift"]["holdings_source"] == body["concentration"]["source"]
        assert drift_row["current_value_krw"] == conc_row["market_value_krw"] == 1_100_000.0
        assert drift_row["current_frac"] * 100.0 == pytest.approx(conc_row["weight_pct"])

    def test_the_reader_writes_nothing(self, dirs, snapshot_path, curve_path):
        """읽기 전용 계약 — 계기판 조회가 원장·book 을 건드리면 러너와 경합한다."""
        write_json(curve_path, _equity_ledger_doc())
        part = self._partition(dirs)
        write_json(part / "portfolio_targets.json", _targets_doc(("005930", 0.04)))
        book_path = part / "shadow_book.json"
        write_json(book_path, _book_doc(("005930", 100_000.0, 10, 110_000.0), realized=-100_000.0))
        before = {
            path: path.read_bytes() for path in (curve_path, part / "portfolio_targets.json", book_path)
        }

        self._body(dirs, snapshot_path, curve_path)

        assert {path: path.read_bytes() for path in before} == before


class TestPortfolioCompositionAdvice:
    """DK-5: 구성 조언(제약 관측 + 등가중 편차) — ADVISORY_ONLY · 주문·요청 0.

    입력은 이미 해소된 블록(집중도·목표)과 표면 스냅샷·스크린 스냅샷뿐이다. 이 카드가 새 원장을
    읽거나 사이징·주문 경로를 건드리면 안 된다.
    """

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=Path(curve_path).parents[2] / "observe",
        ))

    def _partition(self, dirs) -> Path:
        _state_dir, log_dir = dirs
        part = Path(log_dir) / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        return part

    def _body(self, dirs, snapshot_path, curve_path):
        return self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

    def _with_holdings(self, snapshot_path, *rows, analyses=(), deep=(), external=None):
        """표면 스냅샷 1건 — 보유행 + (선택) 분석 identity·2층 정본·외부 컨텍스트 섹션.

        ``deep`` = ``(종목, 밸류 percentile, 퀄리티 percentile)`` 로 ``company_analysis.items[]
        .context.screen.deep`` 를 만든다(SC-4 가 표면 export 시점에 붙이는 2층 정본 자리 그대로).
        ``external`` 은 별도 트랙 생산자의 섹션을 그대로 얹는다 — ``None`` = 그 트랙이 안 돈 상태.
        """
        from stockbot.shared.contracts.core_screen import (
            FAMILY_MOMENTUM,
            FAMILY_QUALITY,
            FAMILY_VALUE,
        )

        doc = _surface_doc()
        doc["positions"] = {
            "rows": list(rows), "book_source": "shadow_book",
            "blank_reason": None, "error": None,
        }
        items: dict[str, dict] = {}
        for symbol, sector in analyses:
            items[symbol] = {"symbol": symbol, "quick": {"identity": {"sector": sector}}}
        for symbol, value_pctl, quality_pctl in deep:
            item = items.setdefault(symbol, {"symbol": symbol, "quick": {"identity": {}}})
            item["context"] = {"screen": {"deep": {
                "rank": 1,
                "composite_score": 91.5,
                "trading_date": "2026-08-13",
                "family_scores": {
                    FAMILY_VALUE: value_pctl,
                    FAMILY_QUALITY: quality_pctl,
                    FAMILY_MOMENTUM: None,
                },
            }}}
        if items:
            doc["company_analysis"] = {"status": "VALID", "items": list(items.values())}
        if external is not None:
            doc["external_context_features"] = external
        write_json(snapshot_path, doc)
        return doc

    def _write_screen(self, curve_path, *, rows, trading_date="2026-08-14", thin=()):
        """실 producer(``build_core_screen``)로 만든 스크린 스냅샷 — 손으로 짠 dict 가 아니다.

        ``rows`` = ``(종목, 섹터)`` 이고 앞에 올수록 축 값이 높다. percentile 기준을 **전시장**으로
        고정(``min_sector_group`` 을 표본보다 크게)해 등수가 입력 순서와 일치하게 만든다 — 섹터 캡
        검증에 필요한 것은 "누가 몇 위인가"의 결정성이지 산업내 분포가 아니다. ``thin`` 종목은
        거래대금을 임계 아래로 넣어 producer 가 스스로 ``thin_liquidity`` 태그를 붙이게 한다.
        """
        from stockbot.shared.contracts.core_screen import save_core_screen_snapshot
        from stockbot.strategies.ranking.core_screen import (
            CoreScreenParams,
            ScreenInput,
            build_core_screen,
        )

        inputs = [
            ScreenInput(
                symbol=symbol, name=f"종목{symbol}", board="KOSPI", sector=sector,
                sector_code=sector, market_cap_100m=10_000 - i,
                earnings_yield=0.10 - 0.005 * i, sales_yield=1.0 - 0.05 * i,
                book_to_price=1.0 - 0.05 * i, roe_pct=20.0 - i,
                operating_yield=0.10 - 0.005 * i, momentum_12_7=0.20 - 0.005 * i,
                median_turnover_krw=5e7 if symbol in thin else 5e8,
                close=10_000.0, close_date=trading_date.replace("-", ""),
                fiscal_period_end=trading_date.replace("-", ""), months_accumulated=12,
            )
            for i, (symbol, sector) in enumerate(rows)
        ]
        snapshot = build_core_screen(
            inputs, market="KR", trading_date=trading_date,
            generated_at_utc=f"{trading_date}T08:00:00+00:00",
            price_asof=trading_date.replace("-", ""),
            momentum_window=("20250721", "20251223"),
            value_asof=trading_date.replace("-", ""),
            sector_asof=trading_date.replace("-", ""),
            params=CoreScreenParams(top_n=5, min_sector_group=99, min_market_obs=2),
        )
        save_core_screen_snapshot(
            snapshot, observe_dir=Path(curve_path).parents[2] / "observe"
        )
        return snapshot

    def _screen_block(self, dirs, snapshot_path, curve_path):
        return self._body(dirs, snapshot_path, curve_path)["composition_advice"]["screen"]

    # ------------------------------------------------------------------ 결손 정직
    def test_no_holdings_and_no_targets_says_why_instead_of_an_empty_card(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())

        advice = self._body(dirs, snapshot_path, curve_path)["composition_advice"]

        assert advice["status"] == "MISSING" and advice["blank_reason"]
        assert advice["execution_authority"] == "ADVISORY_ONLY"

    def test_targets_without_holdings_still_compare_against_equal_weight(
        self, dirs, snapshot_path, curve_path,
    ):
        """보유 전이라도 목표가 있으면 등가중 편차는 정의된다(빈 카드로 접지 않는다)."""
        write_json(curve_path, _equity_ledger_doc())
        write_json(
            self._partition(dirs) / "portfolio_targets.json",
            _targets_doc(("005930", 0.10), ("000660", 0.02)),
        )

        advice = self._body(dirs, snapshot_path, curve_path)["composition_advice"]
        equal = advice["equal_weight"]

        assert advice["status"] == "PRESENT"
        # 예산 12% 를 2종목에 등가중 = 6% → 편차 +4%p / -4%p.
        assert equal["mode"] == "VS_TARGETS" and equal["target_count"] == 2
        assert equal["equal_weight_frac"] == pytest.approx(0.06)
        assert equal["target_budget_frac"] == pytest.approx(0.12)
        deviations = {row["symbol"]: row["deviation_pp"] for row in equal["rows"]}
        assert deviations["005930"] == pytest.approx(4.0)
        assert deviations["000660"] == pytest.approx(-4.0)
        assert equal["max_abs_deviation_pp"] == pytest.approx(4.0)
        # 보유가 없으면 제약 관측은 사유를 낸다(0% 표를 그리지 않는다).
        assert advice["constraints"]["blank_reason"]

    def test_without_targets_the_equal_weight_line_is_the_admission_default(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )

        from stockbot.shared.contracts.portfolio_ledger import DEFAULT_CORE_TARGET_WEIGHT_FRAC

        equal = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["equal_weight"]

        assert equal["mode"] == "REFERENCE_LINE" and equal["rows"] == []
        assert equal["equal_weight_frac"] == DEFAULT_CORE_TARGET_WEIGHT_FRAC
        assert equal["blank_reason"]

    # ------------------------------------------------------------------ 제약 관측
    def test_constraints_observe_the_contract_caps_on_capital_weights(
        self, dirs, snapshot_path, curve_path,
    ):
        """자본 1,000만 · 005930 110만(11% — 캡 초과) · 000660 85만(8.5% — 근접)."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            _position_row("000660", qty=10, entry=85_000.0, current=85_000.0),
        )

        advice = self._body(dirs, snapshot_path, curve_path)["composition_advice"]
        k = advice["constraints"]

        assert advice["status"] == "PRESENT" and advice["basis"] == "CAPITAL"
        assert k["single_name_cap_pct"] == 10.0 and k["near_cap_pct"] == 8.0
        assert [row["symbol"] for row in k["over_cap_rows"]] == ["005930"]
        assert k["over_cap_rows"][0]["over_cap_pp"] == pytest.approx(1.0)
        assert [row["symbol"] for row in k["near_cap_rows"]] == ["000660"]
        # UCITS 5/10/40 관측: 5% 초과 종목 합 19.5% ≤ 40%.
        assert k["concentrated_symbol_count"] == 2
        assert k["concentrated_sum_pct"] == pytest.approx(19.5)
        assert k["concentrated_over_cap"] is False
        assert k["concentrated_total_cap_pct"] == 40.0
        # 실보유는 계약의 강제 대상이 아니라는 사실을 카드가 말해야 한다(관측→판정 승격 금지).
        assert "관측" in k["contract_note"]
        # 집중도 카드와 **같은 값**을 쓴다(재계산 0 · 같은 화면 두 분모 금지).
        body = self._body(dirs, snapshot_path, curve_path)
        assert k["hhi"] == body["concentration"]["hhi"]
        assert k["effective_positions"] == body["concentration"]["effective_positions"]
        assert advice["equity_krw"] == body["concentration"]["equity_krw"]

    def test_sector_exposure_is_a_convention_line_not_a_threshold(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            _position_row("000660", qty=10, entry=85_000.0, current=85_000.0),
            analyses=(("005930", "전기전자"),),
        )

        sectors = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["sectors"]

        assert sectors["rows"] == [
            {"sector": "전기전자", "weight_pct": pytest.approx(11.0), "symbol_count": 1},
        ]
        assert sectors["sector_count"] == 1        # 행 상한과 무관한 전체 수(잘린 사실 은폐 금지)
        assert sectors["unknown_symbol_count"] == 1
        assert sectors["unknown_weight_pct"] == pytest.approx(8.5)
        assert sectors["convention_low_pct"] == 20.0 and sectors["convention_high_pct"] == 25.0
        assert "관례" in sectors["convention_note"] and "근거가 아닙니다" in sectors["convention_note"]
        assert sectors["unknown_note"] and "추정" not in sectors["rows"][0]["sector"]

    def test_missing_analysis_leaves_the_sector_axis_blank_with_a_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )

        sectors = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["sectors"]

        assert sectors["rows"] == [] and sectors["unknown_symbol_count"] == 1
        assert "추정하지 않습니다" in sectors["blank_reason"]

    def test_screen_candidates_state_the_backfill_reason_when_absent(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )

        screen = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["screen"]

        assert screen["rows"] == [] and screen["status"] == "UNAVAILABLE"
        assert screen["blank_reason"] and "스크린" in screen["blank_reason"]

    # ------------------------------------------------------------- 선별 근거(evidence)
    def test_a_candidate_row_carries_the_axes_and_values_that_ranked_it(
        self, dirs, snapshot_path, curve_path,
    ):
        """"왜 이 후보인가" = 축 id·값·출처·as-of. 등수만 있는 칩은 근거가 아니다."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        screen = self._screen_block(dirs, snapshot_path, curve_path)
        row = screen["rows"][0]
        axes = {axis["axis"]: axis for axis in row["evidence"]["axes"]}

        assert row["symbol"] == "000660" and row["rank"] == 1 and row["name"] == "종목000660"
        assert row["evidence"]["status"] == "PRESENT"
        # 1층 percentile 3축이 값·출처·as-of 와 함께 실린다(단위 라벨로 수익률 오독 차단).
        for axis in ("value_percentile", "quality_percentile", "momentum_percentile"):
            assert axes[axis]["source"] == "CORE_SCREEN_L1"
            assert axes[axis]["as_of"] == "2026-08-14"
            assert axes[axis]["unit"] == "PERCENTILE"
            assert axes[axis]["value"] is not None
        assert row["evidence"]["value_pctl"] == axes["value_percentile"]["value"]
        # 섹터 축: 보유도 분석도 안 한 후보라 계약 색인에 없고 스크린 업종으로 폴백한다(출처 각인).
        assert axes["sector"]["value"] == "반도체"
        assert row["sector_source"] == "CORE_SCREEN_SECTOR"
        # percentile 기준(전시장/산업내)과 표본 수도 함께 — 같은 숫자의 다른 의미를 구분한다.
        assert row["evidence"]["percentile_basis"] == "MARKET"

    def test_a_suspicious_row_carries_its_caution_tags_instead_of_a_clean_score(
        self, dirs, snapshot_path, curve_path,
    ):
        """값이 있어도 의심할 이유(스크린 flags)는 근거와 함께 실린다(조용한 정상 위장 금지)."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        self._write_screen(
            curve_path, rows=(("000660", "반도체"), ("051910", "화학")), thin=("000660",),
        )

        row = self._screen_block(dirs, snapshot_path, curve_path)["rows"][0]

        assert row["symbol"] == "000660"
        assert [c["flag"] for c in row["evidence"]["cautions"]] == ["thin_liquidity"]
        assert row["evidence"]["cautions"][0]["label"] == "거래대금 얇음"

    def test_the_slate_caps_one_sector_and_defers_the_rest_with_a_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        """섹터 캡은 **버리기가 아니라 미루기**다 — 캡에 걸린 후보는 사유와 함께 남는다."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        self._write_screen(curve_path, rows=(
            ("000660", "반도체"), ("000990", "반도체"), ("001440", "반도체"),
            ("051910", "화학"), ("006400", "화학"), ("035420", "서비스"),
        ))

        screen = self._screen_block(dirs, snapshot_path, curve_path)
        sectors = [row["sector"] for row in screen["rows"]]

        assert screen["sector_cap"] == 2 and screen["max_names"] == 5
        assert sectors.count("반도체") == 2
        assert [row["symbol"] for row in screen["rows"]] == [
            "000660", "000990", "051910", "006400", "035420",
        ]
        deferred = {row["symbol"]: row for row in screen["deferred"]}
        assert deferred["001440"]["deferred_reason"] == "SECTOR_CAP"
        assert "버린 것이 아닙니다" in deferred["001440"]["deferred_note"]
        # 보류된 후보도 근거 축을 그대로 들고 있다(사라진 것이 아님을 값으로 증명).
        assert deferred["001440"]["evidence"]["value_pctl"] is not None
        assert screen["pool_count"] == 6      # 풀은 상한과 무관하게 전수를 센다
        assert any("동일 섹터 최대 2종목" in note for note in screen["notes"])

    def test_the_slate_stops_at_the_max_names_and_names_the_next_in_line(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        self._write_screen(curve_path, rows=(
            ("000660", "반도체"), ("000990", "반도체"), ("001440", "반도체"),
            ("051910", "화학"), ("006400", "화학"), ("035420", "서비스"), ("035720", "통신"),
        ))

        screen = self._screen_block(dirs, snapshot_path, curve_path)
        deferred = {row["symbol"]: row["deferred_reason"] for row in screen["deferred"]}

        assert len(screen["rows"]) == 5 and screen["pool_count"] == 7
        assert deferred["001440"] == "SECTOR_CAP" and deferred["035720"] == "MAX_NAMES"
        assert screen["deferred_count"] == 2

    def test_held_and_targeted_symbols_never_enter_the_slate(
        self, dirs, snapshot_path, curve_path,
    ):
        """이미 가진 자리를 다시 제안하지 않는다(기존 필터 계약 회귀)."""
        write_json(curve_path, _equity_ledger_doc())
        write_json(self._partition(dirs) / "portfolio_targets.json", _targets_doc(("051910", 0.04)))
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        self._write_screen(curve_path, rows=(
            ("005930", "전기전자"), ("051910", "화학"), ("000660", "반도체"),
        ))

        screen = self._screen_block(dirs, snapshot_path, curve_path)

        assert [row["symbol"] for row in screen["rows"]] == ["000660"]
        assert screen["pool_count"] == 1

    def test_the_second_layer_is_shown_beside_the_first_not_instead_of_it(
        self, dirs, snapshot_path, curve_path,
    ):
        """SC-3 DART 정본은 1층 근사를 **덮어쓰지 않고 병기**한다(무엇이 교정됐는지 보여야 한다)."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            analyses=(("005930", "전기전자"),),
            deep=(("005930", 88.0, 71.5),),
        )
        self._write_screen(curve_path, rows=(("005930", "반도체"), ("000660", "반도체")))

        row = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["evidence"]["rows"][0]
        axes = {axis["axis"]: axis for axis in row["axes"]}

        assert row["symbol"] == "005930"
        assert axes["value_percentile"]["source"] == "CORE_SCREEN_L1"
        assert axes["deep_value_percentile"]["source"] == "CORE_SCREEN_DEEP_L2"
        assert axes["deep_value_percentile"]["value"] == 88.0
        assert axes["deep_quality_percentile"]["value"] == 71.5
        assert axes["deep_value_percentile"]["as_of"] == "2026-08-13"   # 2층은 자기 기준일
        assert axes["value_percentile"]["as_of"] == "2026-08-14"        # 1층은 그날 스크린
        assert row["value_pctl"] is not None and row["value_pctl"] != row["deep_value_pctl"]
        # 보유의 섹터는 계약 색인(분석 identity)이 이기고 스크린 업종은 폴백일 뿐이다.
        assert row["sector"] == "전기전자" and row["sector_source"] == "SURFACE_SECTOR_INDEX"

    def test_the_slate_never_mixes_two_sector_vocabularies_in_one_cap(
        self, dirs, snapshot_path, curve_path,
    ):
        """섹터 라벨 소스는 축마다 하나다 — 어휘를 섞으면 같은 산업이 두 칸을 먹어 캡이 샌다.

        같은 종목이 계약 색인(분석 identity)에서는 "전기·전자", 스크린 업종 마스터에서는 "반도체"로
        불린다. 후보 슬레이트는 **전원 스크린 어휘**(캡이 성립하는 유일한 전수 커버), 보유 근거표는
        섹터 노출 카드와 같은 **계약 색인 어휘**를 쓰고, 후보 행의 보유 비중 비교도 스크린 어휘로
        잰 값이어야 한다(다른 자로 잰 두 수를 한 칸에서 비교하지 않는다).
        """
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            analyses=(("005930", "전기·전자"),),
        )
        self._write_screen(curve_path, rows=(("005930", "반도체"), ("000660", "반도체")))

        advice = self._body(dirs, snapshot_path, curve_path)["composition_advice"]
        candidate = advice["screen"]["rows"][0]
        held = advice["evidence"]["rows"][0]

        assert advice["screen"]["sector_label_source"] == "CORE_SCREEN_SECTOR"
        assert candidate["symbol"] == "000660"
        assert candidate["sector"] == "반도체" and candidate["sector_source"] == "CORE_SCREEN_SECTOR"
        # 보유 비중 비교는 후보와 **같은 어휘**로 잰 값이다(11% = 005930 의 자본 비중).
        assert candidate["held_sector_weight_pct"] == pytest.approx(11.0)
        assert candidate["held_sector_known_count"] == 1
        # 보유 근거표는 섹터 노출 카드와 같은 계약 색인 어휘를 유지한다.
        assert held["sector"] == "전기·전자" and held["sector_source"] == "SURFACE_SECTOR_INDEX"
        assert advice["sectors"]["rows"][0]["sector"] == "전기·전자"

    def test_the_external_context_axis_joins_by_symbol_when_the_section_exists(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            external={
                "schema": "external_context_features.v1",
                "as_of": "2026-08-14T09:00:00+00:00",
                "rows": [
                    {"symbol": "000660", "aggregate_score": 0.62,
                     "coverage": 0.8, "quality_status": "OK"},
                    {"symbol": "노이즈"},                       # 값 없는 행은 축을 만들지 않는다
                ],
            },
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        screen = self._screen_block(dirs, snapshot_path, curve_path)
        row = screen["rows"][0]
        axes = {axis["axis"]: axis for axis in row["evidence"]["axes"]}

        assert screen["external_context"]["available"] is True
        assert screen["external_context"]["row_count"] == 2
        assert axes["external_context"]["value"] == 0.62
        assert axes["external_context"]["source"] == "EXTERNAL_CONTEXT_FEATURES"
        assert axes["external_context"]["as_of"] == "2026-08-14T09:00:00+00:00"
        assert row["evidence"]["external_coverage"] == 0.8
        assert row["evidence"]["external_quality_status"] == "OK"
        # 그 축이 없는 후보는 나머지 축으로 살아남는다(한 축 결손이 후보를 지우지 않는다).
        other = screen["rows"][1]
        assert other["symbol"] == "051910" and other["evidence"]["external_score"] is None
        assert other["evidence"]["status"] == "PRESENT"

    def test_a_missing_external_context_section_is_a_normal_case_with_a_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        """그 트랙 생산자가 아직 안 돌았으면 **그 축만** 빠진다 — 카드를 접지 않는다."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        screen = self._screen_block(dirs, snapshot_path, curve_path)
        external = screen["external_context"]

        assert external["available"] is False and external["row_count"] == 0
        assert "external_context_features" in external["blank_reason"]
        assert screen["rows"][0]["evidence"]["status"] == "PRESENT"
        assert screen["rows"][0]["evidence"]["axis_count"] >= 4

    def test_an_unknown_external_schema_is_not_read_as_a_score(
        self, dirs, snapshot_path, curve_path,
    ):
        """모양을 모르는 숫자를 근거로 쓰지 않는다 — 사유를 남기고 그 축만 비운다."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            external={
                "schema": "external_context_features.v9",
                "rows": [{"symbol": "000660", "aggregate_score": 9.9}],
            },
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        screen = self._screen_block(dirs, snapshot_path, curve_path)

        assert screen["external_context"]["available"] is False
        assert "external_context_features.v9" in screen["external_context"]["blank_reason"]
        assert screen["rows"][0]["evidence"]["external_score"] is None

    def test_an_empty_external_section_repeats_the_producers_own_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        """생산자가 "대상 종목 없음"으로 빈 섹션을 내면 그 사유를 그대로 옮긴다(내 말로 덮지 않는다).

        생산자 계약(:mod:`trade.application.external_context_features`)의 ``status="EMPTY"`` 모양
        그대로다 — 스키마는 맞고 행만 없는 상태.
        """
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            external={
                "schema": "external_context_features.v1",
                "status": "EMPTY",
                "as_of": "2026-08-14T09:00:00+00:00",
                "rows": [],
                "blank_reason": "외부 컨텍스트 번들 대상 종목이 없습니다.",
            },
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        external = self._screen_block(dirs, snapshot_path, curve_path)["external_context"]

        assert external["available"] is False and external["schema"].endswith(".v1")
        assert external["blank_reason"] == "외부 컨텍스트 번들 대상 종목이 없습니다."
        assert external["as_of"] == "2026-08-14T09:00:00+00:00"

    def test_a_holding_without_any_axis_is_labelled_insufficient_but_kept(
        self, dirs, snapshot_path, curve_path,
    ):
        """근거 부족은 **표기**이지 제외가 아니다(풀 축소 금지 — 화면이 그 사실을 봐야 한다)."""
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )

        evidence = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["evidence"]
        row = evidence["rows"][0]

        assert evidence["status"] == "PRESENT" and evidence["row_count"] == 1
        assert row["symbol"] == "005930" and row["status"] == "INSUFFICIENT"
        assert row["axes"] == [] and row["blank_reason"]
        assert evidence["insufficient_count"] == 1
        assert "새 점수·새 가중을 만들지 않습니다" in evidence["axis_note"]

    def test_a_holding_dropped_from_the_screen_says_so_instead_of_zero_axes(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            analyses=(("005930", "전기전자"),),
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        row = self._body(dirs, snapshot_path, curve_path)["composition_advice"]["evidence"]["rows"][0]

        # 1층 축은 없지만 섹터 축은 살아 있다 — 상태는 PRESENT 이고 0 으로 채우지 않는다.
        assert row["value_pctl"] is None and row["sector"] == "전기전자"
        assert row["status"] == "PRESENT" and row["screen_rank"] is None

    def test_the_evidence_axes_never_change_the_equal_weight_output(
        self, dirs, snapshot_path, curve_path,
    ):
        """근거 축은 **순서·필터·캡**에만 쓴다 — 가중은 등가중 그대로다(측정 없는 가중 변경 금지).

        같은 목표·같은 보유에서 스크린·2층·외부 축을 전부 붙였을 때와 하나도 없을 때의
        ``equal_weight``·``constraints`` 산출이 **바이트 동일**해야 한다.
        """
        write_json(curve_path, _equity_ledger_doc())
        write_json(
            self._partition(dirs) / "portfolio_targets.json",
            _targets_doc(("005930", 0.10), ("000660", 0.02)),
        )
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        bare = self._body(dirs, snapshot_path, curve_path)["composition_advice"]

        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            analyses=(("005930", "전기전자"),),
            deep=(("005930", 88.0, 71.5),),
            external={
                "schema": "external_context_features.v1",
                "rows": [{"symbol": "005930", "aggregate_score": 0.62,
                          "coverage": 0.8, "quality_status": "OK"}],
            },
        )
        self._write_screen(curve_path, rows=(("005930", "반도체"), ("000660", "반도체")))
        enriched = self._body(dirs, snapshot_path, curve_path)["composition_advice"]

        assert enriched["equal_weight"] == bare["equal_weight"]
        assert enriched["constraints"] == bare["constraints"]
        # 근거는 실제로 붙었다(무변경이 "축이 안 붙어서"가 아님을 증명).
        assert enriched["evidence"]["rows"][0]["axis_count"] >= 4

    # ------------------------------------------------------------------ 경계
    def test_the_advice_never_sizes_or_orders_anything(
        self, dirs, snapshot_path, curve_path,
    ):
        """근거 축을 붙여도 산출은 여전히 **표시**다 — 수량·금액·주문 어휘가 payload 에 없다."""
        from stockbot.shared.contracts.candidate_schema import _FORBIDDEN_FIELDS

        write_json(curve_path, _equity_ledger_doc())
        write_json(self._partition(dirs) / "portfolio_targets.json", _targets_doc(("005930", 0.04)))
        self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            analyses=(("005930", "전기전자"),),
            deep=(("005930", 88.0, 71.5),),
            external={
                "schema": "external_context_features.v1",
                "rows": [{"symbol": "000660", "aggregate_score": 0.62,
                          "coverage": 0.8, "quality_status": "OK"}],
            },
        )
        self._write_screen(curve_path, rows=(("000660", "반도체"), ("051910", "화학")))

        advice = self._body(dirs, snapshot_path, curve_path)["composition_advice"]

        forbidden = set(_FORBIDDEN_FIELDS) | {
            "quantity", "shares", "order_qty", "size_krw", "position_size", "notional_krw",
        }
        seen: set[str] = set()

        def walk(node):
            if isinstance(node, dict):
                seen.update(node.keys())
                for value in node.values():
                    walk(value)
            elif isinstance(node, list):
                for value in node:
                    walk(value)

        walk(advice)
        assert not (seen & forbidden), f"조언 payload 에 집행 어휘가 있다: {sorted(seen & forbidden)}"

    def test_the_card_creates_no_order_or_admission_request(
        self, dirs, snapshot_path, curve_path,
    ):
        """조언은 파일을 만들지 않는다 — 편입 job 큐·원장이 그대로여야 한다."""
        state_dir, _log_dir = dirs
        write_json(curve_path, _equity_ledger_doc())
        write_json(self._partition(dirs) / "portfolio_targets.json", _targets_doc(("005930", 0.04)))
        self._with_holdings(
            snapshot_path, _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )
        before = sorted(p.name for p in state_dir.rglob("*"))

        advice = self._body(dirs, snapshot_path, curve_path)["composition_advice"]

        assert sorted(p.name for p in state_dir.rglob("*")) == before
        assert advice["execution_authority"] == "ADVISORY_ONLY"
        assert "사람이 합니다" in advice["advisory_note"]
        # 기대수익 추정·최적화를 하지 않는다는 사실을 payload 가 스스로 말한다.
        assert "1/N" in advice["method_note"]

    def test_one_sector_join_serves_both_consumers(self):
        """DK-5 ⓐ: 종목→섹터 조인은 **계약 모듈 단일 구현**이고 두 소비처가 그것을 그대로 부른다.

        2026-08-16 까지 같은 로직이 대시보드 판독기와 LLM 사실시트에 **두 벌** 있었고 이 테스트는 두
        산출을 대조하는 이원화 가드였다. 2026-08-17 승격
        (:func:`trade.shared.contracts.portfolio_ledger.sector_by_symbol`) 후에는 대조할 두 벌이
        없으므로 검증 목적을 바꾼다 — 삭제하지 않는 이유는 승격이 **실효**인지가 여전히 회귀 대상이기
        때문이다.

          ① **재분기 차단** — 두 소비 모듈이 계약 모듈의 *같은 함수 객체*를 들고 있다(어느 층에
             로컬 재구현이 다시 생기면 여기서 red).
          ② **동작 고정** — 3소스(보유 행 ``sector`` · 수동 lane ``items[].sector`` · 분석
             ``quick.identity.sector``)와 우선순위·정직 결측·라벨 상한을 기대 출력으로 박는다.
          ③ **소비 실효** — 같은 스냅샷에서 LLM 사실시트의 섹터 노출이 그 색인과 일치한다(대시보드
             end-to-end 는 ``test_sector_exposure_is_a_convention_line_not_a_threshold`` 소관).
        """
        from stockbot.analysis import desk_trader_advisor
        from stockbot.shared.contracts.portfolio_ledger import (
            SECTOR_LABEL_MAX_LEN,
            sector_by_symbol,
        )
        from stockbot.surface.dashboard import portfolio_reader

        # ① 소비처 둘 다 계약 모듈의 그 함수다(이름만 같은 사본이면 identity 가 깨진다).
        assert portfolio_reader.sector_by_symbol is sector_by_symbol
        assert desk_trader_advisor.sector_by_symbol is sector_by_symbol

        long_label = "가" * (SECTOR_LABEL_MAX_LEN + 5)
        snapshot = {
            "positions": {
                "rows": [
                    # 보유 행이 섹터를 들고 있다(분석의 "다른값"보다 먼저 본 값이 이긴다).
                    {"symbol": "005930", "sector": "전기전자",
                     "qty_open": 10, "current_price": 100_000.0},
                    # 행에는 없고 분석 identity 에서 온다.
                    {"symbol": "000660", "qty_open": 10, "current_price": 100_000.0},
                    # 라벨 상한 초과는 잘라서 두 표면이 같은 문자열을 본다.
                    {"symbol": "066570", "sector": long_label,
                     "qty_open": 10, "current_price": 50_000.0},
                    {"symbol": ""},  # 빈 종목코드는 색인에 넣지 않는다.
                ],
                "lanes": {"MANUAL_EXTERNAL": {"items": [
                    {"symbol": "035720", "sector": "서비스업"},
                    {"symbol": "051910", "sector": "   "},  # 공백 섹터 = 미상(추정 금지)
                ]}},
            },
            "company_analysis": {"items": [
                {"symbol": "000660", "quick": {"identity": {"sector": "반도체"}}},
                {"symbol": "005930", "quick": {"identity": {"sector": "다른값"}}},
                {"symbol": "207940", "quick": {"identity": {}}},  # 섹터 없는 분석
            ]},
        }

        # ② 3소스 + 우선순위 + 공백/결측 정직 + 라벨 상한.
        assert sector_by_symbol(snapshot) == {
            "005930": "전기전자",                       # 보유 행 소스(분석보다 우선)
            "000660": "반도체",                         # 분석 identity 소스
            "035720": "서비스업",                       # 수동 lane 소스
            "066570": "가" * SECTOR_LABEL_MAX_LEN,      # 상한 절단
        }

        # ③ LLM 사실시트가 그 색인으로 섹터 노출을 만든다. 수동 lane(035720)은 별도 원장이라
        #    색인에는 있어도 투자분 합계에는 들어가지 않는다 — 그 경계까지 함께 고정한다.
        block = desk_trader_advisor.build_portfolio_concentration(snapshot)
        assert {row["sector"]: (row["invested_pct"], row["symbol_count"])
                for row in block["sectors"]} == {
            "전기전자": (40.0, 1), "반도체": (40.0, 1), "가" * SECTOR_LABEL_MAX_LEN: (20.0, 1),
        }
        assert block["sector_unknown_symbol_count"] == 0
        assert "035720" not in {row["symbol"] for row in block["cap_observation"]}

    def test_one_price_ladder_serves_both_consumers(
        self, dirs, snapshot_path, curve_path, monkeypatch,
    ):
        """DK-5 ⓑ: 보유 1행 평가(단가 사다리)도 **계약 모듈 단일 구현**이고 두 소비처가 그것을 부른다.

        2026-08-16 까지 같은 사다리(``current_price`` → ``actual_avg_entry`` → ``entry_price``)가 두
        벌이었다 — 대시보드 판독기는 4-튜플(평가금액·단가·수량·basis), LLM 사실시트는 평가금액
        스칼라. 2026-08-17 승격
        (:func:`trade.shared.contracts.portfolio_ledger.position_row_market_value`) 후 잠그는 축은 위
        섹터 테스트와 같은 셋이다.

          ① **재분기 차단** — 두 소비 모듈이 계약 모듈의 *같은 함수 객체*를 들고 있고 구 로컬
             이름(``_row_market_value``·``_position_row_value``)이 되살아나지 않았다.
          ② **동작 고정** — 사다리 순서·basis 라벨·결측 정직을 기대 출력으로 박는다. 곱을 만들 수
             없을 때 None 이 되는 것은 **평가금액뿐**이고 단가·수량·basis 는 계속 나온다(0 강등 금지).
          ③ **소비 실효** — 사다리를 뒤집으면 화면 카드와 LLM 사실시트가 **함께** 바뀐다(한쪽만
             움직이면 어딘가에 사본이 남았다는 뜻). 뮤테이션은 그 자리에서 복원한다.
        """
        from stockbot.analysis import desk_trader_advisor
        from stockbot.shared.contracts.portfolio_ledger import position_row_market_value
        from stockbot.surface.dashboard import portfolio_reader

        # ① 소비처 둘 다 계약 모듈의 그 함수다 + 구 로컬 구현이 되돌아오지 않았다.
        assert portfolio_reader.position_row_market_value is position_row_market_value
        assert desk_trader_advisor.position_row_market_value is position_row_market_value
        assert not hasattr(portfolio_reader, "_row_market_value")
        assert not hasattr(desk_trader_advisor, "_position_row_value")

        # ② 분기표: (라벨, 행, 기대 4-튜플). 마크가 **양수 유한**일 때만 MARK 이고 그 밖은 취득가
        #    사다리로 내려간다 — 그 경계(0·NaN·inf·비수치)를 전부 고정한다.
        cases: list[tuple[str, dict[str, Any], tuple[Any, Any, Any, str]]] = [
            ("마크 우선(취득가가 있어도 마크가 이긴다)",
             {"qty_open": 10, "current_price": 110_000.0,
              "actual_avg_entry": 100_000.0, "entry_price": 90_000.0},
             (1_100_000.0, 110_000.0, 10, "MARK")),
            ("마크 결측 → 실평단",
             {"qty_open": 10, "current_price": None,
              "actual_avg_entry": 100_000.0, "entry_price": 90_000.0},
             (1_000_000.0, 100_000.0, 10, "COST")),
            ("마크 0 → 실평단(0 은 시세가 아니다)",
             {"qty_open": 10, "current_price": 0.0,
              "actual_avg_entry": 100_000.0, "entry_price": 90_000.0},
             (1_000_000.0, 100_000.0, 10, "COST")),
            ("마크 NaN → 실평단(NaN 을 값으로 취급하지 않는다)",
             {"qty_open": 10, "current_price": float("nan"),
              "actual_avg_entry": 100_000.0, "entry_price": 90_000.0},
             (1_000_000.0, 100_000.0, 10, "COST")),
            ("마크 inf → 실평단",
             {"qty_open": 10, "current_price": float("inf"),
              "actual_avg_entry": 100_000.0, "entry_price": 90_000.0},
             (1_000_000.0, 100_000.0, 10, "COST")),
            ("마크 비수치 → 실평단",
             {"qty_open": 10, "current_price": "110000",
              "actual_avg_entry": 100_000.0, "entry_price": 90_000.0},
             (1_000_000.0, 100_000.0, 10, "COST")),
            ("실평단 0 → 진입가(사다리 3단째)",
             {"qty_open": 10, "actual_avg_entry": 0.0, "entry_price": 90_000.0},
             (900_000.0, 90_000.0, 10, "COST")),
            ("가격 전무 → UNKNOWN(0 원으로 강등하지 않는다)",
             {"qty_open": 10},
             (None, None, 10, "UNKNOWN")),
            ("수량 0 → 평가금액만 None, 단가·수량·basis 는 그대로",
             {"qty_open": 0, "current_price": 110_000.0},
             (None, 110_000.0, 0, "MARK")),
            ("수량 음수 → 같은 규약(부호를 곱해 음의 평가액을 만들지 않는다)",
             {"qty_open": -3, "current_price": 110_000.0},
             (None, 110_000.0, -3, "MARK")),
            ("수량 bool → 수량 아님(True 를 1주로 읽지 않는다)",
             {"qty_open": True, "current_price": 110_000.0},
             (None, 110_000.0, None, "MARK")),
            ("수량 float → 수량 아님(주식은 정수 단위)",
             {"qty_open": 10.0, "current_price": 110_000.0},
             (None, 110_000.0, None, "MARK")),
            ("반올림은 원 단위 소수 2자리",
             {"qty_open": 3, "current_price": 1_234.567},
             (3_703.7, 1_234.567, 3, "MARK")),
        ]
        for label, row, expected in cases:
            assert position_row_market_value(row) == expected, label

        # ②-b LLM 사실시트가 그 4-튜플의 **평가금액만** 소비해도 구 스칼라 구현과 의미가 같다:
        #     수량 비정상 행은 값이 아니라 ``unvalued`` 로 세어진다(0 원 보유로 위장 금지).
        block = desk_trader_advisor.build_portfolio_concentration({"positions": {"rows": [
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
            _position_row("000660", qty=0, entry=85_000.0, current=85_000.0),
            _position_row("035720", qty=10, entry=0.0, current=None),
        ]}})
        assert block["valued_count"] == 1 and block["unvalued_count"] == 2
        assert block["market_value_total_krw"] == 1_100_000.0

        # ③ 뮤테이션 = 사다리 두 단을 맞바꾼다(마크 자리에 취득가). 승격이 실효면 두 표면이 함께
        #    110만 → 100만 으로 움직인다.
        write_json(curve_path, _equity_ledger_doc())
        doc = self._with_holdings(
            snapshot_path,
            _position_row("005930", qty=10, entry=100_000.0, current=110_000.0),
        )

        def _price_ladder_reversed(row):
            swapped = dict(row)
            swapped["current_price"] = row.get("actual_avg_entry")
            swapped["actual_avg_entry"] = row.get("current_price")
            return position_row_market_value(swapped)

        def _both_surfaces() -> tuple[float | None, float | None]:
            return (
                desk_trader_advisor.build_portfolio_concentration(doc)["market_value_total_krw"],
                self._body(dirs, snapshot_path, curve_path)["concentration"]["rows"][0][
                    "market_value_krw"
                ],
            )

        assert _both_surfaces() == (1_100_000.0, 1_100_000.0)      # 뮤테이션 전
        monkeypatch.setattr(
            desk_trader_advisor, "position_row_market_value", _price_ladder_reversed,
        )
        monkeypatch.setattr(
            portfolio_reader, "position_row_market_value", _price_ladder_reversed,
        )
        assert _both_surfaces() == (1_000_000.0, 1_000_000.0)      # 둘 다 함께 움직인다
        monkeypatch.undo()
        assert _both_surfaces() == (1_100_000.0, 1_100_000.0)      # 복원


# KP-5a: 편입 요청은 exit thesis(퇴출 계획) 없이는 400 이다 — 라우트 테스트 공용 계획 body.
_THESIS_BODY = {
    "target_price_krw": 92000,
    "target_action": "TRIM_TO_HALF",
    "thesis_note": "HBM 증설 사이클 초입 · 산업내 밸류 상위",
    "invalidation_note": "HBM 수주 취소 또는 영업이익 2개 분기 연속 감소",
    "review_horizon_days": 90,
}


class TestPortfolioAdmissionRoute:
    """KP-3b: 편입/제거는 **요청 마커**만 만들고 목표 원장은 워커가 쓴다.

    대시보드가 원장을 직접 쓰면 워커와 2-writer 가 되어 ``save_target_set`` 의 revision 가드가
    TOCTOU 로 뚫린다(둘 다 rev N 을 읽고 둘 다 rev N+1 을 쓰면 한 쪽 편입이 사라진다). 이 클래스가
    그 경계(라우트 = job write only · 원장 무접촉)와 정직 표기를 잠근다.
    """

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        # KP-5c: 리뷰 카드가 SC-2 스크린 스냅샷을 읽으므로 observe 루트도 **격리**한다 —
        # 기본값(data/observe)이면 테스트가 실데이터에 의존한다.
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=Path(curve_path).parents[2] / "observe",
        ))

    def _partition(self, dirs) -> Path:
        _state_dir, log_dir = dirs
        part = Path(log_dir) / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        return part

    # ------------------------------------------------------------------ 요청 마커
    def test_admit_writes_only_a_pending_job_marker_never_the_ledger(
        self, dirs, snapshot_path, curve_path,
    ):
        state_dir, log_dir = dirs
        client = self._client(dirs, snapshot_path, curve_path)

        res = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": _THESIS_BODY,
        })

        assert res.status_code == 200
        payload = res.json()
        assert payload["ok"] is True and payload["status"] == "PENDING"
        assert payload["kind"] == "ADMIT" and payload["target_weight_frac"] == 0.04
        assert payload["reason_codes"] == ["core_accumulation"]
        # 원장 반영이 아직임을 숨기지 않는다.
        assert payload["ledger_apply"] == "PENDING_WORKER"
        markers = list((Path(state_dir) / "portfolio_admission_jobs").glob("*.json"))
        assert len(markers) == 1
        marker = json.loads(markers[0].read_text(encoding="utf-8"))
        assert marker["schema_version"] == "portfolio_admission_job.v1"
        assert marker["analysis_revision"] == "rev-1" and marker["actor"] == "desk"
        # 목표 원장은 이 라우트가 만들지 않는다(워커 단일 writer).
        assert not (Path(log_dir) / "counterfactual" / "portfolio_targets.json").exists()
        assert not (Path(log_dir) / "counterfactual" / "portfolio_events.jsonl").exists()

    def test_remove_requires_a_reason_and_rejects_pnl_inputs(
        self, dirs, snapshot_path, curve_path,
    ):
        client = self._client(dirs, snapshot_path, curve_path)

        no_reason = client.post("/api/portfolio/jobs", json={
            "kind": "REMOVE", "symbol": "005930",
        })
        forbidden = client.post("/api/portfolio/jobs", json={
            "kind": "REMOVE", "symbol": "005930", "reason_codes": ["pnl_rank"],
        })

        assert no_reason.status_code == 400 and "사유" in no_reason.json()["error"]
        assert forbidden.status_code == 400 and "하드 차단" in forbidden.json()["error"]

    @pytest.mark.parametrize("body", [
        {},                                            # symbol 없음
        {"symbol": "005930"},                          # kind 없음
        {"kind": "TRIM", "symbol": "005930"},          # 미지원 kind
        {"kind": "RETARGET", "symbol": "005930"},      # 재목표인데 새 비중이 없다
        {"kind": "RETARGET", "symbol": "005930", "target_weight_frac": "0.06"},   # 문자열 비중
        {"kind": "RETARGET", "symbol": "005930", "target_weight_frac": 0.06},     # 감축 사유·근거 0
        {"kind": "ADMIT", "symbol": "005930"},         # provenance 없음
    ])
    def test_malformed_requests_are_refused_with_a_reason(
        self, dirs, snapshot_path, curve_path, body,
    ):
        res = self._client(dirs, snapshot_path, curve_path).post("/api/portfolio/jobs", json=body)

        assert res.status_code == 400 and res.json()["ok"] is False and res.json()["error"]

    def test_retarget_writes_a_pending_marker_with_the_requested_weight(
        self, dirs, snapshot_path, curve_path,
    ):
        """재목표 = 편입 기본비중(4%)에서 벗어나는 유일한 경로 — 요청이 그 값을 들고 온다."""
        state_dir, log_dir = dirs
        client = self._client(dirs, snapshot_path, curve_path)

        up = client.post("/api/portfolio/jobs", json={
            "kind": "RETARGET", "symbol": "005930", "target_weight_frac": 0.06,
            "analysis_revision": "rev-1",
        })
        down = client.post("/api/portfolio/jobs", json={
            "kind": "RETARGET", "symbol": "000660", "target_weight_frac": 0.02,
            "reason_codes": ["fundamental_deterioration"],
        })

        assert up.status_code == 200 and up.json()["kind"] == "RETARGET"
        assert up.json()["target_weight_frac"] == 0.06
        # 증액 사유는 화면이 고르지 않는다 — 편입과 같은 기본 라벨을 job 층이 채운다.
        assert up.json()["reason_codes"] == ["core_accumulation"]
        assert up.json()["ledger_apply"] == "PENDING_WORKER"
        assert down.status_code == 200 and down.json()["target_weight_frac"] == 0.02
        assert down.json()["reason_codes"] == ["fundamental_deterioration"]
        markers = sorted(
            (
                json.loads(path.read_text(encoding="utf-8"))
                for path in (Path(state_dir) / "portfolio_admission_jobs").glob("*.json")
            ),
            key=lambda row: row["symbol"],
        )
        assert [row["kind"] for row in markers] == ["RETARGET", "RETARGET"]
        assert markers[0]["analysis_revision"] is None       # 000660 감축 = 근거 없음
        assert markers[1]["analysis_revision"] == "rev-1"    # 005930 증액 = 근거 동봉
        # 원장은 이 라우트가 만들지 않는다(워커 단일 writer).
        assert not (Path(log_dir) / "counterfactual" / "portfolio_targets.json").exists()
        assert not (Path(log_dir) / "counterfactual" / "portfolio_events.jsonl").exists()

    def test_a_reduction_cannot_smuggle_a_pnl_reason_or_an_admit_label(
        self, dirs, snapshot_path, curve_path,
    ):
        """감축도 매도 결정이다 — 제거와 같은 하드 차단·같은 어휘 경계가 요청 즉시 걸린다."""
        client = self._client(dirs, snapshot_path, curve_path)

        forbidden = client.post("/api/portfolio/jobs", json={
            "kind": "RETARGET", "symbol": "005930", "target_weight_frac": 0.02,
            "reason_codes": ["price_vs_avg_entry"],
        })
        wrong_vocab = client.post("/api/portfolio/jobs", json={
            "kind": "RETARGET", "symbol": "005930", "target_weight_frac": 0.02,
            "reason_codes": ["core_accumulation"],
        })

        assert forbidden.status_code == 400 and "하드 차단" in forbidden.json()["error"]
        assert wrong_vocab.status_code == 400 and "RETARGET 감축" in wrong_vocab.json()["error"]

    def test_admit_cannot_choose_its_own_weight_through_the_route(
        self, dirs, snapshot_path, curve_path,
    ):
        """동일가중 규율: 편입 비중은 서버 기본값이고 요청 body 가 그것을 바꾸지 못한다."""
        res = self._client(dirs, snapshot_path, curve_path).post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "target_weight_frac": 0.09, "exit_thesis": _THESIS_BODY,
        })

        assert res.status_code == 200 and res.json()["target_weight_frac"] == 0.04

    def test_admit_without_a_plan_is_refused_at_the_route(
        self, dirs, snapshot_path, curve_path,
    ):
        """KP-5a: 계획 없는 편입은 요청 마커도 만들어지지 않는다(라우트가 기본값을 지어내지 않는다)."""
        state_dir, _log_dir = dirs
        client = self._client(dirs, snapshot_path, curve_path)

        missing = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
        })
        not_object = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": "92000원에 절반",
        })
        broken = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": {**_THESIS_BODY, "target_action": "SELL_EVERYTHING"},
        })
        no_invalidation = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": {**_THESIS_BODY, "invalidation_note": "  "},
        })

        assert missing.status_code == 400 and "exit thesis" in missing.json()["error"]
        assert not_object.status_code == 400 and "object" in not_object.json()["error"]
        assert broken.status_code == 400 and "target_action" in broken.json()["error"]
        assert no_invalidation.status_code == 400
        assert "invalidation_note" in no_invalidation.json()["error"]
        assert not list((Path(state_dir) / "portfolio_admission_jobs").glob("*.json"))

        ok = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": _THESIS_BODY,
        })
        assert ok.status_code == 200
        # 접수된 계획을 그대로 되돌려준다(화면이 자기 입력이 아니라 응답으로 확인한다).
        assert ok.json()["exit_thesis"]["target_price_krw"] == 92000
        assert ok.json()["exit_thesis"]["target_action"] == "TRIM_TO_HALF"
        marker = json.loads(
            next((Path(state_dir) / "portfolio_admission_jobs").glob("*.json")).read_text("utf-8")
        )
        assert marker["exit_thesis"]["invalidation_note"] == _THESIS_BODY["invalidation_note"]

    def test_a_removal_request_cannot_carry_a_plan(self, dirs, snapshot_path, curve_path):
        """제거는 계획의 종료다 — 계획된 익절은 사유 어휘(thesis_target_reached)로 남는다."""
        client = self._client(dirs, snapshot_path, curve_path)

        with_plan = client.post("/api/portfolio/jobs", json={
            "kind": "REMOVE", "symbol": "005930", "reason_codes": ["thesis_target_reached"],
            "exit_thesis": _THESIS_BODY,
        })
        planned_exit = client.post("/api/portfolio/jobs", json={
            "kind": "REMOVE", "symbol": "005930", "reason_codes": ["thesis_target_reached"],
        })

        assert with_plan.status_code == 400 and "exit_thesis" in with_plan.json()["error"]
        assert planned_exit.status_code == 200
        assert planned_exit.json()["reason_codes"] == ["thesis_target_reached"]

    def test_the_jobs_route_is_write_only(self, dirs, snapshot_path, curve_path):
        """GET 은 없다 — 상태 조회는 ``/api/portfolio`` 하나(표면이 두 진실을 갖지 않는다)."""
        assert self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio/jobs").status_code == 405

    # ------------------------------------------------------------------ 목표·요청 투영
    def test_targets_block_offers_the_contract_removal_vocabulary(
        self, dirs, snapshot_path, curve_path,
    ):
        """제거 사유 선택지는 **계약 어휘 전체**다 — 화면이 자기 목록을 들면 원장이 거부할 코드를 권한다."""
        from stockbot.shared.contracts.portfolio_ledger import (
            DEFAULT_CORE_TARGET_WEIGHT_FRAC,
            REMOVE_REASONS,
            SINGLE_NAME_ENTRY_CAP_FRAC,
        )

        targets = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["targets"]

        assert targets["status"] == "MISSING" and targets["rows"] == []
        assert targets["blank_reason"] and targets["error"] is None
        assert {item["code"] for item in targets["remove_reason_options"]} == set(REMOVE_REASONS)
        assert all(item["label"] for item in targets["remove_reason_options"])
        assert targets["default_admit_weight_frac"] == DEFAULT_CORE_TARGET_WEIGHT_FRAC
        assert targets["single_name_cap_frac"] == SINGLE_NAME_ENTRY_CAP_FRAC

    def test_targets_block_projects_the_ledger_rows_with_their_provenance(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        write_json(
            self._partition(dirs) / "portfolio_targets.json",
            _targets_doc(("005930", 0.04), ("000660", 0.06), revision=3),
        )

        targets = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["targets"]

        assert targets["status"] == "PRESENT" and targets["revision"] == 3
        assert [row["symbol"] for row in targets["rows"]] == ["000660", "005930"]
        row = targets["rows"][1]
        assert row["sleeve"] == "CORE" and row["target_weight_frac"] == 0.04
        assert row["admission"]["source"] == "COMPANY_ANALYSIS"
        assert row["admission"]["analysis_revision"] == "rev-2026-08-03T01:00:00Z"
        assert row["reason_labels"] == ["코어 장기 모아가기"]
        assert targets["weight_total_frac"] == pytest.approx(0.10)

    def test_targets_block_projects_the_exit_thesis_and_the_distance_to_target(
        self, dirs, snapshot_path, curve_path,
    ):
        """KP-5a: 계획을 화면까지 관통 투영하고, 거리·기한을 지어내지 않는다.

        ①계획 있는 목표 = 목표가·행동 라벨·기한 만료일 + **신선한 마크가 있을 때만** 거리
        ②마크 없는 목표 = 거리 대신 사유 ③계획 없는 구 목표 = 빈칸이 아니라 사유
        ④입력 어휘·기본값은 계약에서 나온다."""
        from stockbot.shared.contracts.portfolio_ledger import (
            DEFAULT_EXIT_ACTION,
            DEFAULT_REVIEW_HORIZON_DAYS,
            EXIT_THESIS_ACTIONS,
            ExitThesis,
            PortfolioAdmission,
            PortfolioTarget,
            PortfolioTargetSet,
        )
        from stockbot.shared.paths import marks_path

        state_dir, _log_dir = dirs
        admission = PortfolioAdmission(
            source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
            analysis_revision="rev-1",
        )
        planned = PortfolioTarget(
            symbol="005930", sleeve="CORE", target_weight_frac=0.04, admission=admission,
            added_date="2026-08-05", reason_codes=("core_accumulation",),
            exit_thesis=ExitThesis(
                target_price_krw=92000.0, target_action=DEFAULT_EXIT_ACTION,
                thesis_note="HBM 증설 사이클", invalidation_note="HBM 수주 취소",
                review_horizon_days=90,
            ),
        )
        unmarked = PortfolioTarget(
            symbol="035720", sleeve="CORE", target_weight_frac=0.04, admission=admission,
            added_date="2026-08-05", reason_codes=("core_accumulation",),
            exit_thesis=ExitThesis(
                target_price_krw=60000.0, target_action=DEFAULT_EXIT_ACTION,
                thesis_note="턴어라운드", invalidation_note="광고 매출 역성장",
            ),
        )
        legacy = PortfolioTarget(
            symbol="000660", sleeve="CORE", target_weight_frac=0.04, admission=admission,
            added_date="2026-08-01", reason_codes=("core_accumulation",),
        )
        write_json(
            self._partition(dirs) / "portfolio_targets.json",
            PortfolioTargetSet(
                revision=4, asof_utc="2026-08-05T02:00:00+00:00", mode="counterfactual",
                targets=(planned, unmarked, legacy),
            ).to_dict(),
        )
        write_json(marks_path(state_dir), {"version": 1, "marks": {
            "005930": {"price": 80000.0, "at": datetime.now(UTC).isoformat()},
        }})

        targets = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["targets"]

        rows = {row["symbol"]: row for row in targets["rows"]}
        plan = rows["005930"]["exit_thesis"]
        assert plan["target_price_krw"] == 92000.0
        assert plan["target_action"] == DEFAULT_EXIT_ACTION and plan["target_action_label"]
        assert plan["invalidation_note"] == "HBM 수주 취소"
        assert plan["price_basis"] == "LIVE_MARK" and plan["price_krw"] == 80000.0
        assert plan["distance_to_target_pct"] == pytest.approx(15.0)
        assert plan["review_due_date"] == "2026-11-03"       # 2026-08-05 + 90 달력일
        assert plan["distance_blank_reason"] is None
        assert rows["005930"]["exit_thesis_blank_reason"] is None

        # ② 마크 없는 목표 = 거리를 지어내지 않고 사유를 낸다.
        no_mark = rows["035720"]["exit_thesis"]
        assert no_mark["distance_to_target_pct"] is None and no_mark["distance_blank_reason"]
        assert no_mark["price_krw"] is None and no_mark["review_due_date"] is None

        # ③ 계획 없는 구 목표 = 사유(빈칸 금지).
        assert rows["000660"]["exit_thesis"] is None
        assert "계획 미기록" in rows["000660"]["exit_thesis_blank_reason"]

        # ④ 입력 어휘·기본값은 계약이 소유한다.
        assert {item["code"] for item in targets["exit_action_options"]} == set(EXIT_THESIS_ACTIONS)
        assert all(item["label"] for item in targets["exit_action_options"])
        assert targets["default_exit_action"] == DEFAULT_EXIT_ACTION
        assert targets["default_review_horizon_days"] == DEFAULT_REVIEW_HORIZON_DAYS

    def test_a_corrupt_target_ledger_is_not_shown_as_no_targets(
        self, dirs, snapshot_path, curve_path,
    ):
        (self._partition(dirs) / "portfolio_targets.json").write_text("{corrupt", encoding="utf-8")

        targets = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["targets"]

        assert targets["status"] == "UNREADABLE" and targets["error"]
        assert targets["rows"] == []

    def test_pending_and_failed_requests_are_both_visible(
        self, dirs, snapshot_path, curve_path,
    ):
        """실패를 숨기면 사용자는 버튼이 고장난 줄 알고 같은 요청을 반복한다(§3-O⑤)."""
        from stockbot.portfolio.portfolio_admission_jobs import (
            apply_portfolio_admission_job,
        )

        state_dir, log_dir = dirs
        client = self._client(dirs, snapshot_path, curve_path)
        failing = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": _THESIS_BODY,
        }).json()["request_id"]
        # 저장된 분석이 없는 observe 디렉토리 → 워커 적용은 FAILED 로 끝난다(provenance 실존 확인).
        observe_dir = Path(log_dir).parent / "observe_empty"
        apply_portfolio_admission_job(
            state_dir, observe_dir, request_id=failing, ledger_dir=log_dir,
        )
        waiting = client.post("/api/portfolio/jobs", json={
            "kind": "REMOVE", "symbol": "000660", "reason_codes": ["thesis_invalidated"],
        }).json()["request_id"]

        jobs = client.get("/api/portfolio").json()["pending_jobs"]

        assert [row["request_id"] for row in jobs["rows"]] == [waiting]
        assert jobs["rows"][0]["kind"] == "REMOVE"
        assert jobs["failure_count"] == 1
        failure = jobs["recent_failures"][0]
        assert failure["request_id"] == failing and "종목분석" in failure["detail"]

    def test_desk_request_then_worker_drain_lands_in_the_targets_and_drift_tables(
        self, dirs, snapshot_path, curve_path, tmp_path,
    ):
        """끝-끝 배선: 데스크 버튼 → job → 워커 드레인 → 목표 원장 → 같은 화면의 두 표.

        요청만 저장되고 화면에 도달하지 않으면 사용자는 버튼이 먹통이라고 읽는다(§3-O 소비자까지가
        완결). 편입 직후 보유가 0 이므로 드리프트는 **최대 언더웨이트(NOT_HELD)** 여야 한다 — 적립
        루프가 가장 먼저 사야 할 행이 그것이다."""
        from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
        from stockbot.portfolio.portfolio_admission_jobs import (
            drain_portfolio_admission_jobs,
        )
        from tests.unit.test_company_analysis import _analysis

        state_dir, log_dir = dirs
        observe_dir = tmp_path / "observe_store"
        analysis = _analysis()
        CompanyAnalysisStore(observe_dir).save(analysis)
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {"rows": [], "book_source": "shadow_book",
                            "blank_reason": None, "error": None}
        write_json(snapshot_path, doc)
        client = self._client(dirs, snapshot_path, curve_path)
        client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": analysis.identity.symbol,
            "analysis_revision": analysis.revision, "exit_thesis": _THESIS_BODY,
        })

        processed = drain_portfolio_admission_jobs(state_dir, observe_dir, ledger_dir=log_dir)
        body = client.get("/api/portfolio").json()

        assert [job.status.value for job in processed] == ["SUCCEEDED"]
        targets = body["targets"]
        assert targets["status"] == "PRESENT" and targets["revision"] == 1
        assert [row["symbol"] for row in targets["rows"]] == [analysis.identity.symbol]
        assert targets["rows"][0]["admission"]["analysis_revision"] == analysis.revision
        assert body["pending_jobs"]["rows"] == []          # 처리 완료 = 대기 목록에서 사라진다
        drift = body["drift"]
        assert drift["status"] == "PRESENT"
        assert [(row["symbol"], row["status"]) for row in drift["rows"]] == [
            (analysis.identity.symbol, "NOT_HELD")
        ]
        assert drift["summary"]["band_exceeded"] == 1     # 목표 4% · 보유 0 = 최대 언더웨이트
        assert body["targets_reconcile"]["status"] == "MATCH"

    def test_desk_retarget_then_worker_drain_moves_the_weight_in_both_tables(
        self, dirs, snapshot_path, curve_path, tmp_path,
    ):
        """끝-끝 배선: 데스크 비중 변경 → job → 워커 드레인 → 목표 원장 → 목표·드리프트 표.

        요청만 저장되고 화면 숫자가 그대로면 사용자는 버튼이 먹통이라고 읽는다(§3-O 소비자까지가
        완결). 목표 4% → 6% 는 드리프트 표의 목표 열까지 함께 움직여야 한다."""
        from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
        from stockbot.portfolio.portfolio_admission_jobs import (
            drain_portfolio_admission_jobs,
        )
        from tests.unit.test_company_analysis import _analysis

        state_dir, log_dir = dirs
        observe_dir = tmp_path / "observe_store"
        analysis = _analysis()
        CompanyAnalysisStore(observe_dir).save(analysis)
        symbol = analysis.identity.symbol
        write_json(curve_path, _equity_ledger_doc())
        doc = _surface_doc()
        doc["positions"] = {"rows": [], "book_source": "shadow_book",
                            "blank_reason": None, "error": None}
        write_json(snapshot_path, doc)
        client = self._client(dirs, snapshot_path, curve_path)
        client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": symbol, "analysis_revision": analysis.revision,
            "exit_thesis": _THESIS_BODY,
        })
        drain_portfolio_admission_jobs(state_dir, observe_dir, ledger_dir=log_dir)

        client.post("/api/portfolio/jobs", json={
            "kind": "RETARGET", "symbol": symbol, "target_weight_frac": 0.06,
            "analysis_revision": analysis.revision,
        })
        processed = drain_portfolio_admission_jobs(state_dir, observe_dir, ledger_dir=log_dir)
        body = client.get("/api/portfolio").json()

        assert [job.status.value for job in processed] == ["SUCCEEDED"]
        targets = body["targets"]
        assert targets["revision"] == 2 and targets["rows"][0]["target_weight_frac"] == 0.06
        assert targets["rows"][0]["added_date"]          # 편입일은 재목표로 사라지지 않는다
        assert body["pending_jobs"]["rows"] == []
        assert [(row["symbol"], row["target_frac"]) for row in body["drift"]["rows"]] == [
            (symbol, 0.06)
        ]
        assert body["targets_reconcile"]["status"] == "MATCH"

    def test_the_targets_block_publishes_the_retarget_input_grid(
        self, dirs, snapshot_path, curve_path,
    ):
        """입력 격자(스텝·하한)와 계약 캡을 서버가 내려준다 — 화면이 자기 숫자를 들면 원장이
        거부할 값을 사용자에게 권한다."""
        from stockbot.surface.dashboard.portfolio_reader import (
            RETARGET_MIN_WEIGHT_FRAC,
            RETARGET_STEP_FRAC,
        )

        targets = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["targets"]

        assert targets["retarget_step_frac"] == RETARGET_STEP_FRAC
        assert targets["retarget_min_weight_frac"] == RETARGET_MIN_WEIGHT_FRAC
        assert 0.0 < RETARGET_MIN_WEIGHT_FRAC < targets["single_name_cap_frac"]

    def test_a_stalled_running_request_is_surfaced_instead_of_blocking_forever(
        self, dirs, snapshot_path, curve_path,
    ):
        """CR-4: 워커가 적용 도중 죽으면 job 은 RUNNING 으로 남는다(자동 재시도 금지 = 중복 사건 방지).

        화면이 그것을 "처리 중"으로만 보여주면 그 종목의 편입/제거가 **영구 봉쇄**된다 — 나이와
        stalled 플래그를 실어 UI 가 봉쇄를 풀 수 있게 한다."""
        from stockbot.portfolio.portfolio_admission_jobs import PortfolioAdmissionJobStore

        state_dir, _log_dir = dirs
        client = self._client(dirs, snapshot_path, curve_path)
        request_id = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": _THESIS_BODY,
        }).json()["request_id"]
        # 11분 전에 시작해 아직 RUNNING = 워커가 처리 도중 종료된 상태.
        started = (datetime.now(UTC) - timedelta(minutes=11)).isoformat()
        PortfolioAdmissionJobStore(state_dir).start(request_id, started_at=started)

        jobs = client.get("/api/portfolio").json()["pending_jobs"]

        row = jobs["rows"][0]
        assert row["status"] == "RUNNING" and row["stalled"] is True
        assert row["age_seconds"] > 600 and row["stall_threshold_seconds"] == 600
        assert jobs["stalled_count"] == 1
        assert "멈춰" in jobs["stall_reason"]

    def test_a_long_waiting_pending_request_says_the_worker_may_be_down(
        self, dirs, snapshot_path, curve_path,
    ):
        """PENDING 이 오래 묵는 것은 아무도 드레인하지 않는다는 뜻이다(워커 미가동) — 원인이 다르므로
        RUNNING 잔류와 다른 사유를 낸다."""
        from stockbot.portfolio.portfolio_admission_jobs import submit_portfolio_admission

        state_dir, _log_dir = dirs
        submit_portfolio_admission(
            state_dir, kind="REMOVE", symbol="005930", actor="desk",
            reason_codes=("thesis_invalidated",),
            requested_at=(datetime.now(UTC) - timedelta(hours=2)).isoformat(),
        )

        jobs = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["pending_jobs"]

        assert jobs["rows"][0]["stalled"] is True
        assert "워커 미가동" in jobs["stall_reason"]

    def test_the_drift_block_states_when_its_current_column_was_observed(
        self, dirs, snapshot_path, curve_path,
    ):
        """F10/F11: "현재%" 의 기준시각·괴리·마크 부재를 드리프트가 직접 말한다(집중도와 같은 등급).

        카드 as-of 를 목표 revision 시각으로 쓰면 화면은 "목표를 정한 시각"을 "보유를 관측한 시각"
        으로 읽는다 — 두 시각은 다른 자리에 실린다."""
        # 최신행이 종목별 분해를 들고 있는 원장 = 사다리 ① 단(분자·분모·as-of 전부 원장).
        write_json(curve_path, _ledger_doc_with_weights())
        write_json(
            self._partition(dirs) / "portfolio_targets.json", _targets_doc(("005930", 0.04)),
        )
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=110_000.0)],
            "as_of": "2026-08-03T07:00:00+00:00",
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)

        drift = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["drift"]

        assert drift["targets_asof_utc"] == "2026-08-03T02:00:00+00:00"   # 목표 시각
        assert drift["holdings_asof"] == "2026-08-03T06:00:00+00:00"      # 보유 마크 시각(원장 행)
        assert "상한" in drift["holdings_asof_caveat"]
        assert drift["holdings_asof"] != drift["targets_asof_utc"]
        assert drift["unmarked_position_count"] == 0
        # 스냅샷 합계(110만) vs 원장 보유가치(110만) — 같은 계산을 집중도와 공유한다.
        assert drift["value_divergence_pct"] == pytest.approx(
            self._client(dirs, snapshot_path, curve_path).get(
                "/api/portfolio").json()["concentration"]["value_divergence_pct"]
        )

    def test_the_snapshot_fallback_ladder_says_its_numerator_and_denominator_disagree(
        self, dirs, snapshot_path, curve_path,
    ):
        """3단 사다리 = 분자(표면 스냅샷) + 분모(원장). 기준시각이 다르다는 사실을 사유로 말한다(F11③)."""
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [_position_row("005930", qty=10, entry=100_000.0, current=110_000.0)],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)
        ledger = _equity_ledger_doc()
        # 최신행이 구 행(position_weights 없음)이고 book 도 없어 스냅샷 폴백으로 떨어진다.
        write_json(curve_path, ledger)

        drift = self._client(dirs, snapshot_path, curve_path).get(
            "/api/portfolio").json()["drift"]

        assert drift["holdings_source"] == "SURFACE_SNAPSHOT"
        assert "분자" in drift["holdings_note"] and "분모" in drift["holdings_note"]

    def test_reading_the_dashboard_never_applies_a_request(
        self, dirs, snapshot_path, curve_path,
    ):
        """조회가 job 을 소비하면 워커 없이 원장이 바뀐다 — reader 는 읽기만 한다."""
        state_dir, log_dir = dirs
        client = self._client(dirs, snapshot_path, curve_path)
        request_id = client.post("/api/portfolio/jobs", json={
            "kind": "ADMIT", "symbol": "005930", "analysis_revision": "rev-1",
            "exit_thesis": _THESIS_BODY,
        }).json()["request_id"]
        marker = Path(state_dir) / "portfolio_admission_jobs" / f"{request_id}.json"
        before = marker.read_bytes()

        client.get("/api/portfolio")

        assert marker.read_bytes() == before
        assert not (Path(log_dir) / "counterfactual" / "portfolio_targets.json").exists()


# ── 전략카드/섹터/미장 슬라이스 라우트 (/api/sector_rs · /api/us/scan) ──────────────────


class TestSectorRsRoute:
    # W0: /api/sector_rs 라우트 제거(프론트 호출 0) — 섹션 검증은 /api/surface 경유 유지.
    def test_offline_honest_blank(self, client):
        sec = client.get("/api/surface").json()["sector_rs"]
        assert sec["sectors"] == [] and sec.get("error") is None

    def test_reflects_snapshot_section(self, client, snapshot_path):
        doc = _surface_doc()
        doc["sector_rs"] = {
            "sectors": [{"sector": "반도체", "rs_pct": 2.5, "rank": 1,
                         "member_count": 12, "is_leading": True, "is_lagging": False}],
            "market": "KR", "ref_date": "20260612", "asof": "2026-06-15T00:00:00+00:00",
            "age_minutes": 10.0, "freshness": "fresh", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)
        sec = client.get("/api/surface").json()["sector_rs"]
        assert sec["sectors"][0]["sector"] == "반도체" and sec["sectors"][0]["is_leading"]


class TestUsSectorEtfHoldingsRoute:
    """W11-A ``/api/us/sector_etf_holdings`` — 워커 슬롯 산출물의 read-only 투영.

    이 라우트는 **소속 판정이 아니라 2차 관측**이다: 섹터 RS·섹터 캡은 계속 NASDAQ 스크리너를
    쓰고, 여기서 나오는 것은 불일치 계량뿐이다(가중 0). 부재·손상·비교 미계산이 각각 다른
    문장으로 나가는지도 함께 잠근다(빈 카드 위장 금지).
    """

    def _client(self, dirs, snapshot_path, us_state):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path, us_state_dir=us_state,
        ))

    @staticmethod
    def _payload(**over):
        doc = {
            "schema": "us_sector_etf_holdings.v1",
            "utc_date": "2026-09-05",
            "generated_at_utc": "2026-09-05T13:00:00Z",
            "source": "SPDR Select Sector ETF daily holdings (ssga.com)",
            "attribution": "State Street Investment Management — SPDR fund daily holdings",
            "license": {"status": "PUBLISHER_TERMS_UNVERIFIED", "note": "약관 미확인"},
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
            "role": "OBSERVATION_ONLY_NOT_SECTOR_SSOT",
            "funds": [{
                "fund_ticker": "XLK", "fund_name": "Technology Select Sector SPDR",
                "as_of": "2026-09-04", "holding_count": 73,
                "holdings": [{"symbol": "NVDA", "weight_pct": 14.9}],
            }],
            "comparison": {
                "per_fund": [{
                    "fund_ticker": "XLK", "fund_name": "Technology Select Sector SPDR",
                    "as_of": "2026-09-04", "holdings": 73, "labeled": 73, "unlabeled": 0,
                    "modal_sector": "Technology", "modal_count": 56, "disagree": 17,
                    "label_counts": {"Technology": 56, "Consumer Discretionary": 17},
                }],
                "fund_count": 1, "symbol_count": 73, "labeled_total": 73,
                "unlabeled_total": 0, "disagree_total": 17, "multi_fund_symbols": [],
                "basis": "NASDAQ 라벨의 펀드별 최빈값 대비 이탈 수.",
            },
            "health": {"status": "OK", "source_errors": [], "empty_sources": [],
                       "fund_count": 1},
        }
        doc.update(over)
        return doc

    def test_missing_observation_says_which_slot_is_idle(self, dirs, snapshot_path, tmp_path):
        client = self._client(dirs, snapshot_path, tmp_path / "us_state_empty")
        body = client.get("/api/us/sector_etf_holdings").json()
        assert body["status"] == "MISSING" and body["disagreements"] == []
        assert "us_sector_etf_holdings" in body["blank_reason"]

    def test_projects_the_disagreement_report_without_recomputing(
        self, dirs, snapshot_path, tmp_path,
    ):
        us_state = tmp_path / "us_state"
        us_state.mkdir()
        write_json(us_state / "us_sector_etf_holdings.json", self._payload())

        body = self._client(dirs, snapshot_path, us_state).get(
            "/api/us/sector_etf_holdings"
        ).json()

        assert body["status"] == "OK" and body["decision_weight"] == 0.0
        assert body["role"] == "OBSERVATION_ONLY_NOT_SECTOR_SSOT"
        row = body["disagreements"][0]
        assert row["fund_ticker"] == "XLK" and row["disagree"] == 17
        assert row["modal_sector"] == "Technology"
        assert body["disagree_total"] == 17 and body["labeled_total"] == 73
        # 보유 **목록**은 화면 응답에 싣지 않는다(원장이 소유 — 응답 비대화 방지).
        assert body["funds"][0]["holding_count"] == 73
        assert "holdings" not in body["funds"][0]
        assert body["license"]["status"] == "PUBLISHER_TERMS_UNVERIFIED"

    def test_a_corrupt_file_is_broken_not_an_empty_card(self, dirs, snapshot_path, tmp_path):
        us_state = tmp_path / "us_state"
        us_state.mkdir()
        (us_state / "us_sector_etf_holdings.json").write_text("{not json", encoding="utf-8")

        body = self._client(dirs, snapshot_path, us_state).get(
            "/api/us/sector_etf_holdings"
        ).json()

        assert body["status"] == "BROKEN" and body["disagreements"] == []
        assert "계약" in body["blank_reason"]

    def test_holdings_without_a_comparison_state_the_reason(self, dirs, snapshot_path, tmp_path):
        """스크리너 당일 캐시가 없던 회차 — 보유는 있고 계량만 없다(그 사실을 말한다)."""
        us_state = tmp_path / "us_state"
        us_state.mkdir()
        write_json(us_state / "us_sector_etf_holdings.json", self._payload(comparison={
            "status": "NOT_COMPUTED",
            "blank_reason": "비교 대상 섹터 맵이 주어지지 않았다(호출자 미주입).",
        }))

        body = self._client(dirs, snapshot_path, us_state).get(
            "/api/us/sector_etf_holdings"
        ).json()

        assert body["disagreements"] == []
        assert body["comparison_status"] == "NOT_COMPUTED"
        assert "비교 대상 섹터 맵" in body["blank_reason"]


class TestUsScanRoute:
    def test_offline_when_no_us_candidates(self, dirs, snapshot_path, tmp_path):
        # 기본 us_candidates_dir 은 리포 상대경로(실파일 존재 가능) — 반드시 격리 dir 주입
        state_dir, log_dir = dirs
        c = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            us_candidates_dir=tmp_path / "us_none",
        ))
        us = c.get("/api/us/scan").json()
        assert us["available"] is False and us["items"] == []
        assert us["blank_reason"] and us.get("error") is None

    def test_serves_latest_us_candidate_file(self, dirs, snapshot_path, tmp_path):
        us_dir = tmp_path / "us_candidates"
        us_dir.mkdir()
        write_json(us_dir / "US_CLOSE_2026-07-10.json", {
            "schema_version": "candidate.v1", "trading_date": "2026-07-10",
            "market": "US", "scan_mode": "CLOSE",
            "created_at_utc": "2026-07-10T21:00:00+00:00",
            # 이 테스트는 whitelist 라우팅을 검증한다. 실제 시계에 따라 만료돼 목적과 무관하게
            # 깨지지 않도록 유효기간 축은 먼 미래로 격리한다(만료 판정은 UsObserveReader 단위 테스트).
            "expires_at": "2099-07-10T20:00:00-04:00",
            "data_quality": {"status": "OK", "provider": "kis_us", "stale_symbols": []},
            "provenance": {"run_id": "abc123def456", "generator": "stockbot.strategies.us_scan"},
            "candidates": [{
                "rank": 1, "symbol": "NVDA", "context_score": 88.0,
                "intraday_potential_score": 60.0, "swing_context_score": 90.0,
                "candidate_types": ["SWING_TREND"], "capture_price": 210.96,
                "key_levels": {"prior_high": 212.0, "resistance": 215.5},
                "engine_votes": [{"engine": "US_MOMENTUM_12_1", "family": "trend",
                                  "pctile": 97.0, "raw": 0.2}],
                "opaque_secret_like": "DROP-ME",
            }],
        })
        state_dir, log_dir = dirs
        c = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            us_candidates_dir=us_dir,
        ))
        us = c.get("/api/us/scan").json()
        assert us["available"] is True and us["count"] == 1
        item = us["items"][0]
        assert item["symbol"] == "NVDA" and item["candidate_types"] == ["SWING_TREND"]
        assert item["prior_high"] == 212.0 and item["votes"][0]["engine"] == "US_MOMENTUM_12_1"
        assert "DROP-ME" not in c.get("/api/us/scan").text  # whitelist 투영(opaque 미노출)
        assert us["provenance"]["run_id"] == "abc123def456"

    def test_broken_us_file_is_broken_not_crash(self, dirs, snapshot_path, tmp_path):
        us_dir = tmp_path / "us_candidates"
        us_dir.mkdir()
        (us_dir / "US_CLOSE_2026-07-10.json").write_text("{corrupt", encoding="utf-8")
        state_dir, log_dir = dirs
        c = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            us_candidates_dir=us_dir,
        ))
        us = c.get("/api/us/scan").json()
        assert us["available"] is False and us["error"]


# --- 조작 레이어 B (owner 2026-07-19) — 파일 경계 컨트롤 ----------------------
class TestControlEndpoints:
    """kill/pause = 상태 파일 직접 write(러너 리더와 패리티) · exit = 요청 마커만(집행 무접촉)."""

    def test_kill_on_writes_reader_compatible_file(self, client, dirs):
        from stockbot.risk.kill_switch import read_active
        state_dir, _ = dirs
        r = client.post("/api/control/kill", json={"active": True, "reason": "패닉 급락"})
        assert r.status_code == 200 and r.json()["ok"] is True
        assert r.json()["kill_active"] is True
        # 러너 리더(read_active)가 그대로 읽는다 — 형식 패리티(기계 고정)
        assert read_active(Path(state_dir) / "kill_switch.json") is True

    def test_kill_off_requires_reason(self, client, dirs):
        from stockbot.risk.kill_switch import read_active
        state_dir, _ = dirs
        client.post("/api/control/kill", json={"active": True, "reason": "x"})
        # 사유 없는 해제 = 400 (위험 증가 방향 서버 게이트)
        r = client.post("/api/control/kill", json={"active": False})
        assert r.status_code == 400
        assert read_active(Path(state_dir) / "kill_switch.json") is True  # 여전히 ON
        # 사유 있는 해제 = 성공
        r = client.post("/api/control/kill", json={"active": False, "reason": "상황 종료 확인"})
        assert r.status_code == 200
        assert read_active(Path(state_dir) / "kill_switch.json") is False

    def test_pause_roundtrip_reader_compatible(self, client, dirs):
        from stockbot.risk.kill_switch import read_pause_active
        state_dir, _ = dirs
        p = Path(state_dir) / "entry_pause.json"
        r = client.post("/api/control/pause", json={"active": True, "reason": "점심 변동성 회피"})
        assert r.status_code == 200 and r.json()["entry_paused"] is True
        assert read_pause_active(p) is True   # 러너 게이트 리더와 패리티
        r = client.post("/api/control/pause", json={"active": False})
        assert r.status_code == 200
        assert read_pause_active(p) is False

    def test_exit_writes_marker_only(self, client, dirs):
        import json as _json
        state_dir, _ = dirs
        # reason 필수
        assert client.post("/api/control/exit", json={"symbol": "005930"}).status_code == 400
        r = client.post("/api/control/exit", json={"symbol": "005930", "reason": "구조 붕괴 판단"})
        assert r.status_code == 200
        markers = list((Path(state_dir) / "control_requests").glob("*.json"))
        assert len(markers) == 1
        payload = _json.loads(markers[0].read_text(encoding="utf-8"))
        assert payload["action"] == "manual_exit" and payload["symbol"] == "005930"
        assert payload["schema_version"] == "control_request.v1"
        # GET /api/control 이 pending 을 표시
        assert r.json()["pending_control_requests"] == [markers[0].name]

    def test_control_state_defaults(self, client):
        r = client.get("/api/control")
        assert r.status_code == 200
        j = r.json()
        assert j["kill_active"] is False and j["entry_paused"] is False
        assert j["pending_control_requests"] == []


    def test_control_state_reports_runner_liveness(self, client, monkeypatch):
        """GET /api/control 이 봇 프로세스 생사를 함께 낸다 — 화면이 "진입 개방"과 "봇 가동"을
        따로 표시해야 "정지한 봇에 자동매매 ON" 같은 거짓 상태가 안 생긴다(owner 2026-08-03)."""
        from stockbot.surface.dashboard.dev_reader import DevStatusReader

        monkeypatch.setattr(DevStatusReader, "status", lambda self: {"processes": [
            {"name": "trade_runner", "alive": True}, {"name": "discord_bot", "alive": False},
        ]})
        assert client.get("/api/control").json()["runner_alive"] is True

        monkeypatch.setattr(DevStatusReader, "status", lambda self: {"processes": []})
        assert client.get("/api/control").json()["runner_alive"] is None  # 미상은 지어내지 않는다

    def test_control_state_damaged_files_show_conservative(self, client, dirs):
        """safety-audit C-2: 손상 컨트롤 파일 = 러너 fail-safe(동결)와 같은 방향으로 표시 —
        화면 '정지 아님' vs 코어 '동결 중' 모순 차단(거울 정직)."""
        from stockbot.risk.kill_switch import read_active, read_pause_active
        state_dir, _ = dirs
        kill_p = Path(state_dir) / "kill_switch.json"
        pause_p = Path(state_dir) / "entry_pause.json"
        # non-bool active(손상) — 러너는 True(동결)로 읽는다
        kill_p.write_text('{"active": null}', encoding="utf-8")
        pause_p.write_text('{"active": "yes"}', encoding="utf-8")
        assert read_active(kill_p) is True and read_pause_active(pause_p) is True
        j = client.get("/api/control").json()
        assert j["kill_active"] is True      # 화면도 같은 방향(패리티)
        assert j["entry_paused"] is True
        # 깨진 JSON 도 동일
        kill_p.write_text("{broken", encoding="utf-8")
        assert client.get("/api/control").json()["kill_active"] is True


# --- 자동매매 토글(owner 2026-08-03) — 진입 스위치 + 러너 프로세스 수명 ----------
# 대시보드가 부를 수 있는 유일한 두 argv(공식 런처 위임). 정적 가드는
# tests/unit/test_process_boundary.py::test_dashboard_controls_the_runner_only_through_the_official_launcher.
_LAUNCHER_START_ARGV = ["python", "scripts/restart_bot.py", "start"]
_LAUNCHER_STOP_ARGV = ["python", "scripts/restart_bot.py", "stop", "trade_runner"]


def _assert_launcher_argv(actual: list, template: list) -> None:
    """Runtime replaces leading ``python`` with the venv interpreter — compare the tail."""
    assert list(actual[1:]) == list(template[1:])
    assert actual and actual[0]  # resolved interpreter path


def _assert_detached_kwargs(kwargs: dict) -> None:
    """POSIX uses start_new_session; Windows uses creationflags — either is detached."""
    assert kwargs.get("stdin") is subprocess.DEVNULL
    assert kwargs.get("start_new_session") is True or kwargs.get("creationflags")


@pytest.fixture
def bot_desk(dirs, snapshot_path, tmp_path, monkeypatch):
    """토글 하네스: 실제 프로세스 0(spawn 은 기록만) · 저장소 실파일 무접촉(root = tmp).

    러너 생사는 ``DevStatusReader.status`` 를 주입해 흉내낸다 — 라우트가 그 판정을 쓰는지까지
    함께 고정된다(화면 배지와 같은 소스여야 버튼과 표시가 어긋나지 않는다)."""
    from stockbot.surface.dashboard.dev_reader import DevStatusReader

    state_dir, log_dir = dirs
    spawns: list[dict] = []

    def _fake_popen(argv, **kwargs):
        spawns.append({"argv": list(argv), "kwargs": kwargs})
        return object()

    monkeypatch.setattr(subprocess, "Popen", _fake_popen)
    alive: dict[str, object] = {"value": False}
    monkeypatch.setattr(DevStatusReader, "status", lambda self: {"processes": [
        {"name": "discord_bot", "alive": False},
        {"name": "trade_runner", "alive": alive["value"]},
    ]})
    root = tmp_path / "repo"
    root.mkdir()
    client = TestClient(create_app(
        state_dir, log_dir, surface_snapshot_path=snapshot_path, ops_root=root,
    ))
    return {
        "client": client, "spawns": spawns, "alive": alive, "root": root,
        "pause": Path(state_dir) / "entry_pause.json",
        "log": root / "data" / "observe" / "desk_bot_control.log",
    }


class TestBotControlEndpoint:
    """POST /api/control/bot — ON = 봇 기동 위임 + 진입 개방 · OFF = 진입 잠금 + 봇 정지 위임.

    대표님 2026-08-03: "앱 켜면 그냥 자동매매 배선 없이 ... 내가 자동매매 앱에서 on 누르면
    그제서야 자동매매 시작". 프로세스 수명 소유자는 여전히 공식 런처 하나이고, 이 라우트는 그
    런처를 부르기만 한다(직접 spawn·시그널 금지 = test_process_boundary 가 정적으로도 강제)."""

    def test_on_delegates_start_then_opens_entries(self, bot_desk):
        from stockbot.risk.kill_switch import read_pause_active

        res = bot_desk["client"].post("/api/control/bot", json={"on": True, "reason": "장중 재개"})
        body = res.json()
        spawn = bot_desk["spawns"][0]

        assert res.status_code == 200 and body["ok"] is True
        assert body["runner"] == "start_delegated" and body["entry"] == "released"
        # 기동은 비동기라 응답 시점엔 아직 안 떠 있다 — 정직하게 그대로 낸다(위장 금지).
        assert body["runner_alive"] is False and body["entry_paused"] is False
        assert "수십 초" in body["note"]
        _assert_launcher_argv(spawn["argv"], _LAUNCHER_START_ARGV)
        assert spawn["kwargs"]["cwd"] == str(bot_desk["root"])
        _assert_detached_kwargs(spawn["kwargs"])  # 서버가 죽어도 봇은 산다
        # 앱 설정으로 손대는 env 는 표면 미기동 하나뿐이다. 공용 프로세스 실행기는 Windows
        # 코드페이지와 무관한 로그 계약을 위해 PYTHONIOENCODING만 추가한다.
        # 주문 개방·모드·계좌 키는 operator 소유(무접촉).
        env = spawn["kwargs"]["env"]
        assert env["PYTHONIOENCODING"] == "utf-8"
        assert {
            k: v for k, v in env.items()
            if k != "PYTHONIOENCODING" and os.environ.get(k) != v
        } == {"DISCORD_ENV": os.devnull}
        # 러너 게이트 리더가 그대로 읽는 형식(패리티) + durable 감사 원장
        assert read_pause_active(bot_desk["pause"]) is False
        assert "action=on runner=start_delegated entry=released" in bot_desk["log"].read_text(
            encoding="utf-8")

    def test_on_with_a_running_bot_only_opens_entries(self, bot_desk):
        from stockbot.risk.kill_switch import read_pause_active

        bot_desk["alive"]["value"] = True
        body = bot_desk["client"].post("/api/control/bot", json={"on": True}).json()

        assert body["ok"] is True and body["runner"] == "already_running"
        assert bot_desk["spawns"] == []          # 이중 기동 시도 자체를 하지 않는다
        assert body["entry"] == "released" and read_pause_active(bot_desk["pause"]) is False

    def test_off_locks_entries_first_then_delegates_a_scoped_stop(self, bot_desk):
        from stockbot.risk.kill_switch import read_pause_active

        bot_desk["alive"]["value"] = True
        body = bot_desk["client"].post("/api/control/bot", json={"on": False, "reason": "CPU"}).json()
        spawn = bot_desk["spawns"][0]

        assert body["ok"] is True and body["entry"] == "paused"
        assert body["runner"] == "stop_delegated"
        assert read_pause_active(bot_desk["pause"]) is True
        # 데몬 이름을 지정한 정지만 허용 — 인자 없는 stop 은 discord 표면까지 죽인다.
        _assert_launcher_argv(spawn["argv"], _LAUNCHER_STOP_ARGV)
        assert "discord" not in " ".join(spawn["argv"])

    def test_off_with_a_dead_bot_is_idempotent(self, bot_desk):
        from stockbot.risk.kill_switch import read_pause_active

        body = bot_desk["client"].post("/api/control/bot", json={"on": False}).json()

        assert body["ok"] is True and body["runner"] == "already_stopped"
        assert bot_desk["spawns"] == []
        assert read_pause_active(bot_desk["pause"]) is True

    def test_unknown_liveness_still_delegates_both_ways(self, bot_desk):
        """생사 미상(ps 조회 실패 등)은 "부르는 쪽"이 안전하다 — 런처가 중복 spawn 을 거부하고
        PID 없는 stop 을 no-op 로 흡수한다. 모른다고 손을 놓으면 토글이 먹통이 된다."""
        bot_desk["alive"]["value"] = None

        on = bot_desk["client"].post("/api/control/bot", json={"on": True}).json()
        off = bot_desk["client"].post("/api/control/bot", json={"on": False}).json()

        assert on["runner"] == "start_delegated" and off["runner"] == "stop_delegated"
        _assert_launcher_argv(bot_desk["spawns"][0]["argv"], _LAUNCHER_START_ARGV)
        _assert_launcher_argv(bot_desk["spawns"][1]["argv"], _LAUNCHER_STOP_ARGV)

    def test_repeated_on_delegates_again_and_stays_idempotent_for_the_operator(self, bot_desk):
        """연타 = 대시보드가 다시 위임하고, 중복 기동 거부는 런처가 한다(PID 원장 + cmdline 2중 방어).
        화면 쪽 계약은 "같은 응답을 준다"이다 — 눌러도 아무 일이 없는 것처럼 보이면 안 된다."""
        first = bot_desk["client"].post("/api/control/bot", json={"on": True}).json()
        second = bot_desk["client"].post("/api/control/bot", json={"on": True}).json()

        assert first["ok"] is True and second["ok"] is True
        assert first["runner"] == second["runner"] == "start_delegated"
        assert len(bot_desk["spawns"]) == 2
        _assert_launcher_argv(bot_desk["spawns"][0]["argv"], _LAUNCHER_START_ARGV)
        _assert_launcher_argv(bot_desk["spawns"][1]["argv"], _LAUNCHER_START_ARGV)

    def test_spawn_failure_is_reported_and_leaves_entries_locked(self, bot_desk, monkeypatch):
        """기동 실패인데 진입만 열어두면, 나중에 다른 경로로 러너가 뜨는 순간 운영자가 켠 적 없는
        자동매매가 시작된다 — 못 켰으면 스위치도 건드리지 않는다(안전 방향)."""
        def _boom(argv, **kwargs):
            raise OSError("bash not found")

        monkeypatch.setattr(subprocess, "Popen", _boom)
        res = bot_desk["client"].post("/api/control/bot", json={"on": True})
        body = res.json()

        assert res.status_code == 200 and body["ok"] is False   # UI 가 사유를 그대로 보여준다
        assert body["runner"] == "start_failed" and body["entry"] == "unchanged"
        assert "위임 실패" in body["error"]
        assert not bot_desk["pause"].exists()                    # 진입 스위치 무접촉
        # 방향을 단정하지 않고 실제 현재 상태를 붙인다(파일 부재 기본값 = 개방).
        assert "현재 개방 상태입니다" in body["note"] and body["entry_paused"] is False
        assert "runner=start_failed" in bot_desk["log"].read_text(encoding="utf-8")

    def test_entry_switch_write_failure_is_not_hidden(self, bot_desk, monkeypatch):
        """러너는 떴는데 잠금 해제에 실패한 상태(= 진입 잠금 유지)를 정직하게 낸다."""
        import stockbot.surface.dashboard.app as app_module

        def _boom(path, payload):
            raise OSError("read-only state dir")

        monkeypatch.setattr(app_module, "write_json", _boom)
        body = bot_desk["client"].post("/api/control/bot", json={"on": True}).json()

        assert body["ok"] is False and body["runner"] == "start_delegated"
        assert body["entry"] == "pause_write_failed"
        assert "진입 스위치 write 실패" in body["error"]
        assert "바뀌지 않았습니다" in body["note"]

    def test_on_must_be_bool_and_the_route_is_post_only(self, bot_desk):
        client = bot_desk["client"]

        assert client.post("/api/control/bot", json={}).status_code == 400
        assert client.post("/api/control/bot", json={"on": "true"}).status_code == 400
        assert client.get("/api/control/bot").status_code == 405
        assert bot_desk["spawns"] == [] and not bot_desk["pause"].exists()


class TestDeskRestartEndpoint:
    """POST /api/control/restart — 대시보드 서버+분석 워커 교체를 공식 런처에 위임(SB-4 후속).

    env·설정처럼 소스 mtime 으로 잡히지 않는 변경 반영용(``stock_desk.py --restart``). 러너
    무접촉 — 러너 수명은 ``/api/control/bot`` 토글이 소유하고, 이 라우트는 restart_bot 을
    부르지 않는다."""

    def test_restart_delegates_to_stock_desk_launcher_only(self, bot_desk):
        res = bot_desk["client"].post("/api/control/restart")
        body = res.json()

        assert res.status_code == 200 and body["ok"] is True
        assert "공식 런처" in body["note"] and "러너" in body["note"]
        spawn = bot_desk["spawns"][0]
        argv = [str(a).replace("\\", "/") for a in spawn["argv"]]
        assert argv[1].endswith("scripts/ops/stock_desk.py") and argv[2] == "--restart"
        assert all("restart_bot" not in a for a in argv)  # 러너 런처 무접촉
        _assert_detached_kwargs(spawn["kwargs"])  # 서버가 먼저 죽어도 런처는 산다
        assert "action=restart_backend delegated=True" in bot_desk["log"].read_text(
            encoding="utf-8")

    def test_restart_is_post_only_and_entry_pause_untouched(self, bot_desk):
        assert bot_desk["client"].get("/api/control/restart").status_code == 405
        bot_desk["client"].post("/api/control/restart")
        # 재기동은 진입 스위치를 절대 건드리지 않는다(자동매매 상태 보존).
        assert not bot_desk["pause"].exists()


# index.html 인라인 JS 게이트는 index.html 은퇴(2026-08-16)와 함께 제거 —
# 데스크 셸의 동형 게이트는 아래 test_desk_inline_js_parses 가 담당한다.


def _js_block_at(src: str, open_brace: int) -> int:
    """``src[open_brace] == '{'`` 의 짝이 되는 ``}`` 인덱스. 못 닫으면 -1."""
    depth = 0
    for i in range(open_brace, len(src)):
        if src[i] == "{":
            depth += 1
        elif src[i] == "}":
            depth -= 1
            if depth == 0:
                return i
    return -1


def _js_function_body(html: str, name: str) -> str:
    """desk.html 인라인 JS 에서 ``function <name>(...){...}`` 본문 1개를 중괄호 매칭으로 잘라낸다.

    파일 전체 grep 은 다른 함수의 문자열에 걸려 통과/실패가 둘 다 거짓이 된다 — 검사 단위를 함수
    본문으로 좁힌다. 함수가 없으면(이름 변경·삭제) 그 자체가 회귀이므로 실패시킨다."""
    start = html.find(f"\nfunction {name}(")
    assert start >= 0, f"desk.html 에 {name} 함수가 없다 — 이름이 바뀌었거나 삭제됐다"
    open_brace = html.find("{", html.find(")", start))
    end = _js_block_at(html, open_brace)
    assert end > 0, f"{name} 본문의 중괄호가 닫히지 않는다"
    return html[open_brace : end + 1]


def _js_own_body(html: str, name: str) -> str:
    """``_js_function_body`` 에서 **중첩 함수 본문을 제거**한 그 함수 자신의 문장들.

    카드 조립 함수 안의 행 헬퍼(``row``·``chip`` 등)가 값 없는 한 행을 건너뛰려고 ``return ''`` 을
    쓰는 것은 정상이다 — 카드 전체가 사라지는 것과 전혀 다른 사건이라 같은 잣대로 재면 안 된다."""
    body = _js_function_body(html, name)
    while True:
        at = body.find("function", 1)
        if at < 0:
            break
        open_brace = body.find("{", body.find(")", at))
        end = _js_block_at(body, open_brace) if open_brace > 0 else -1
        if end < 0:
            break
        body = body[:at] + body[end + 1 :]
    return body


# ── STOCK DESK 웹 UI (/desk) — 현행 정본 화면(런처·네이티브 셸이 여는 경로) ────────
class TestDeskSurface:
    """새 데스크 UI: 경량 투영(/api/desk/surface)을 읽고 정본은 /api/surface가 보존한다. —
    주문·네트워크·쓰기 능력 0(read-only floor). 봇 off 여도 200."""

    def test_desk_renders(self, client):
        r = client.get("/desk")
        assert r.status_code == 200
        assert "STOCK DESK" in r.text
        assert "/api/desk/surface" in r.text  # 부팅 투영(봉·이력 본문은 전용 판독기 소관)
        assert "/api/desk/briefing" in r.text  # 첫 화면은 브리핑 전용 초경량 투영
        assert 'href="/atlas"' in r.text
        assert "function requestTossRefresh(" in r.text
        assert "/api/account/toss_refresh" in r.text

    def test_desk_surface_carries_the_same_light_sections_as_the_canonical(
        self, client, snapshot_path
    ):
        """S13: 정본이 이미 신원만 싣는다 — 사이드카는 같은 사실을 같은 형상으로 받는다.

        구 계약(사이드카가 차트 봉·브리핑 이력을 비워 보냄)은 정본에 dense body 가 있을 때의
        보호막이었다. 이제 그 본문 자체가 정본에 없으므로 두 문서가 같아야 하고, 특히
        ``chart_series.items``(신원 인덱스)가 **사이드카에서도 살아 있어야** 데스크
        ``findChartId`` 가 심볼만으로 차트 API 를 부를 수 있다(구 계약에서는 항상 null 이었다).
        """
        chart = {
            "bar_set_id": "bars_000000000000000000000001", "symbol": "005930",
            "market": "KR", "interval": "1d", "as_of": "2026-06-15T06:30:00+00:00",
            "bar_count": 750,
        }
        current = {"brief_id": "brief-current", "session_date": "2026-06-15"}
        write_json(snapshot_path, _surface_doc(
            chart_series={
                "status": "VALID", "count": 1, "items": [chart],
                "bars_delivery": "STOCK_CHART_API",
            },
            market_briefs={
                "status": "VALID",
                "kinds": {"PREMARKET": {"status": "PRODUCED", "items": [current]}},
                "available_dates": ["2026-06-14", "2026-06-15"],
                "history_delivery": "DURABLE_STORE_ONLY",
            },
        ))

        full = client.get("/api/surface").json()
        desk = client.get("/api/desk/surface").json()

        assert full["chart_series"]["items"] == [chart]
        assert desk["chart_series"]["items"] == [chart]
        assert desk["chart_series"]["bars_delivery"] == "STOCK_CHART_API"
        assert desk["market_briefs"]["kinds"]["PREMARKET"]["items"] == [current]
        assert desk["market_briefs"]["available_dates"] == ["2026-06-14", "2026-06-15"]
        assert desk["market_briefs"]["history_delivery"] == "DURABLE_STORE_ONLY"
        assert "history" not in desk["market_briefs"]

    def test_desk_rejects_valid_but_older_sidecar(self, client, snapshot_path):
        from stockbot.shared.paths import desk_surface_snapshot_path
        from stockbot.surface.surface_export import build_desk_surface_projection

        old = _surface_doc(system={"mode": "old-sidecar"})
        write_json(
            desk_surface_snapshot_path(snapshot_path.parent),
            build_desk_surface_projection(old),
        )
        new = _surface_doc(system={"mode": "new-full"})
        write_json(snapshot_path, new)

        desk = client.get("/api/desk/surface").json()

        assert desk["system"]["mode"] == "new-full"

    def test_desk_briefing_projection_keeps_cards_but_omits_nonbrief_bodies(
        self, client, snapshot_path
    ):
        candidates = [
            {
                "symbol": f"{index:06d}", "name": f"종목{index}", "context_score": index,
                "scan_strategy": "momentum", "current_price": 1000 + index,
                "large_internal_body": "x" * 500,
            }
            for index in range(30)
        ]
        write_json(snapshot_path, _surface_doc(
            candidates={"count": 30, "items": candidates, "top": candidates[:20]},
            company_analysis={
                "status": "VALID", "count": 1, "items": [{
                    "symbol": "005930", "market": "KR",
                    "full": {
                        "identity": {"market": "KR", "name": "삼성전자"},
                        "news": [{"title": "저장 뉴스", "url": "https://example.com/news"}],
                        "financial_periods": [{"body": "x" * 5000}],
                    },
                }],
            },
            watchlist={
                "count": 1,
                "rows": [{
                    "symbol": "005930", "name": "삼성전자", "active": True,
                    "observed_price": 70000, "current_price": 71000,
                    "classification": {"large": "x" * 1000},
                }],
                "transition_events": [{"large": "x" * 1000}],
            },
            external_context_features={
                "status": "OBSERVED", "rows": [{
                    "symbol": "005930", "aggregate_score": 60, "coverage": 0.8,
                    "quality_status": "USABLE", "groups": [{"large": "x" * 1000}],
                }],
            },
            scenarios={"items": [{"large": "x" * 5000}]},
        ))

        full_response = client.get("/api/desk/surface")
        briefing_response = client.get("/api/desk/briefing")
        briefing = briefing_response.json()

        assert briefing_response.status_code == 200
        assert briefing["projection"] == "DESK_BRIEFING_V1"
        assert "scenarios" not in briefing
        assert len(briefing["candidates"]["items"]) == 20
        assert "large_internal_body" not in briefing["candidates"]["items"][0]
        assert briefing["company_analysis"]["items"][0]["full"] == {
            "identity": {"market": "KR"},
            "news": [{"title": "저장 뉴스", "url": "https://example.com/news"}],
        }
        assert "classification" not in briefing["watchlist"]["rows"][0]
        assert "transition_events" not in briefing["watchlist"]
        assert "groups" not in briefing["external_context_features"]["rows"][0]
        assert len(briefing_response.content) < len(full_response.content)

    def test_toss_refresh_writes_keyless_marker(self, client, dirs):
        state_dir, _ = dirs
        res = client.post("/api/account/toss_refresh", json={})
        assert res.status_code == 200 and res.json()["ok"] is True
        markers = list((state_dir / "toss_refresh_requests").glob("*.json"))
        assert len(markers) == 1
        assert "TOSS_REFRESH" in markers[0].read_text(encoding="utf-8")

    def test_atlas_renders_core_loops_and_data_paths(self, client):
        r = client.get("/atlas")
        assert r.status_code == 200
        html = r.text
        assert "시스템 지도" in html
        for heading in ("브리핑", "종목 분석", "포트폴리오", "섀도우", "데이터는 어디에", "실시간은 어떻게", "LLM은 어디에"):
            assert heading in html, heading
        for path in (
            "surface_snapshot.json",
            "data/state/quote_poll.json",
            "data/observe/company_analysis/",
            "company_research_advisor",
            "sync_toss_positions.py",
        ):
            assert path in html, path
        assert "qwen2.5:14b" in html
        assert "RESEARCH_ONLY" in html
        assert "LOCKED" in html
        assert "<form" not in html.lower()

    def test_desk_surfaces_process_diagnosis_in_current_system_view(self, client):
        html = client.get("/desk").text

        assert "/api/ops" in html
        assert "function opsProcessCard()" in html
        assert "PID 실행 체인" in html
        assert "RESIDUAL_DASHBOARD" not in html  # 판정 코드는 서버 응답에서만 온다
        assert "opsProcessCard()" in _js_function_body(html, "renderSystem")
        assert "_OPS=d;" in html
        assert "esc(opDiag.status||'UNKNOWN')" in html

    def test_desk_is_read_only(self, client):
        html = client.get("/desk").text.lower()
        assert "<form" not in html
        assert 'method="post"' not in html
        assert client.post("/desk").status_code == 405

    def test_desk_renders_populated_snapshot(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        r = client.get("/desk")
        assert r.status_code == 200
        # 셸은 정적이고 데이터는 클라이언트가 /api/surface 로 받는다(서버 렌더 아님) — 스냅샷 정상 확인
        assert client.get("/api/surface").json()["data_status"] == "live"

    def test_desk_portfolio_view_is_wired_to_its_three_routes(self, client):
        """KP-4.2/4.3: 포트폴리오 화면이 실제로 세 라우트를 소비하는지(§3-O 생산자→소비자 배선).

        라우트만 만들고 화면이 안 부르면 그 데이터는 없는 것과 같다 — 레일 항목·렌더 배선·fetch
        대상까지 한 번에 고정한다."""
        html = client.get("/desk").text

        assert 'data-nav="portfolio"' in html          # 좌측 레일 항목
        assert '<section class="view" id="v-portfolio">' in html
        assert "portfolio:renderPortfolio" in html     # 뷰 렌더 배선
        # W13 §1: 레일 순서는 트레이더의 하루(브리핑→자동매매→후보→포트폴리오)다.
        assert "'brief','auto','scan','portfolio'" in html   # 숫자 단축키 순서
        for route in ("/api/portfolio", "/api/shadow_perf", "/api/cohort"):
            assert route in html, f"desk 가 {route} 를 소비하지 않는다"

    def test_desk_core_screen_card_is_full_width_not_narrow_rail(self, client):
        """owner 2026-08-06: 횡단면 스크린을 우측 좁은 레일(340-440px)에 넣으면 종목명이
        한 글자씩 세로로 깨진다. 카드는 pf-stack 전체 폭에 두고, 9열 표는 dense 최소폭을
        갖는다(가로 스크롤은 .tbl-wrap 이 담당)."""
        html = client.get("/desk").text
        body = _js_function_body(html, "renderPortfolio")

        assert "csCard(_CS)" in body, "포트폴리오가 core 스크린 카드를 그리지 않는다"
        # 우측 좁은 열 안 배치 금지 — pfCoreCard 다음에 붙이던 구 패턴 재발 차단.
        assert "pfCoreCard(pf)+\n        csCard(_CS)" not in body
        assert "pfCoreCard(pf)+csCard(_CS)" not in body
        # 세로 스택 전체 폭 배치(비대칭 레일 몰아넣기 금지).
        assert 'class="pf-stack"' in body
        assert "csCard(_CS)" in body
        card = _js_function_body(html, "csCard")
        assert 'class="dense"' in card, "9열 표에 dense 최소폭 클래스가 없다"
        assert "tag-row" in card, "의심 태그가 칩 단위 wrap 컨테이너 없이 직렬 삽입된다"
        # 실제 CSS 규칙만 본다(주석에 옛 값 이름이 남아 있어도 규칙 값이 바뀌면 실패).
        assert "tbody td.l{white-space:normal; word-break:keep-all; overflow-wrap:break-word;}" in html
        assert "table.dense{min-width:980px;}" in html

    def test_desk_portfolio_layout_uses_horizontal_rows_not_narrow_rail_pile(self, client):
        """owner 2026-08-06: 운용 카드를 우측 레일에 몰지 않고 1:1 가로 짝(.pf-row)으로 배치.

        비대칭 cols 한 덩어리 세로 스택 → 가운데 빵꾸. half 열에 카드를 쌓으면 옆 칸과
        높이가 들쭉날쭉해진다. 짝은 목표|드리프트, 리뷰|core, 브리지|비용, 집중도|종목.

        W13 C1 정정: 같은 높이를 **고정 min-height 로** 맞추던 방식은 폐기했다(빈 카드가 320px
        빈 사각형으로 남아 8칸 중 6칸이 여백이었다 — 인벤토리 §1-2·§7-3). 이제 .pf-row 는
        auto-fit 격자 별칭이고 높이는 내용이 정한다. 빈 카드는 emptyCard 가 한 줄로 접는다."""
        html = client.get("/desk").text
        body = _js_function_body(html, "renderPortfolio")

        assert 'class="pf-stack"' in body
        assert 'class="pf-row"' in body
        # 구 비대칭 몰아넣기 / half 열 세로 스택 — 재발 시 실패.
        assert "pfBridgeCard(pf)+\n        pfTargetsCard(pf)+\n        pfReviewCard(pf)" not in body
        assert "pfTargetsCard(pf)+pfReviewCard(pf)" not in body
        # 1:1 가로 짝(같은 질문의 두 면만 짝짓는다 — 목표 vs 드리프트, 손익 다리 vs 비용,
        # 집중도 vs 종목별). W13 C3 에서 리뷰|core 짝은 풀렸다: 리뷰는 '목표·편입' 그룹이고
        # core 는 'CORE 스크린' 그룹이라 서로 다른 질문에 답한다.
        assert "pfTargetsCard(pf)+pfDriftCard(pf)" in body
        assert "pfBridgeCard(pf)+pfCostCard(_PERF)" in body
        assert "pfConcentrationCard(pf)+pfSymbolCard(_PERF)" in body
        assert "pfReviewGroup()" in body      # 복기 4축(코호트 포함)
        assert "csCard(_CS)" in body
        # 그룹 표제 5개가 트레이더의 읽는 순서를 만든다(카드 20장 평면 나열 폐기 — W13 §2-4).
        groups = ["목표 · 편입 제안", "성과", "CORE 스크린 — 장기 편입 후보", "복기", "학습 — 방향 등급"]
        marks = [body.index("pfGroupHead('" + g + "')") for g in groups]
        assert marks == sorted(marks), f"포트폴리오 블록 순서가 명세와 다르다: {marks}"
        # 카드 격자 = 공통 auto-fit 한 규칙(.grid-auto 와 같은 선언 · 별칭).
        assert (
            ".grid-auto, .pf-row{display:grid; grid-template-columns:repeat(auto-fit,minmax(300px,1fr));"
            in html
        )
        assert ".pf-stack{display:flex; flex-direction:column; gap:12px;}" in html
        # 고정 높이 재발 차단 — 카드 높이는 내용이 정한다.
        assert "min-height:320px" not in html
        assert "min-height:140px" not in html

    def test_desk_portfolio_view_consumes_the_drift_and_reconcile_blocks(self, client):
        """KP-3a: ``/api/portfolio`` 의 ``drift``·``targets_reconcile`` 을 화면이 실제로 읽는지.

        생산자(원장 판독·정합 센서)만 만들고 화면이 안 읽으면 그 데이터는 없는 것과 같다
        (§3-O 생산자→소비자). 4열 정본 키·정합 배지·정직 blank 경로까지 한 번에 고정한다."""
        html = client.get("/desk").text

        assert "pfDriftCard(pf)" in html, "포트폴리오 레일에 드리프트 카드가 배치되지 않았다"
        card = _js_function_body(html, "pfDriftCard")
        assert "pf.drift" in card and "pf.targets_reconcile" in card
        for key in ("target_frac", "current_frac", "drift_pp", "band_pp", "status", "sleeve"):
            assert key in card, f"드리프트 카드가 4열 정본 키 {key} 를 소비하지 않는다"
        assert "blankBlock(" in card, "목표 결손·손상 시 사유를 낼 경로가 없다"
        assert "return '';" not in _js_own_body(html, "pfDriftCard"), "카드가 사유 없이 사라진다"
        # 국장 색 관례(빨강↑/파랑↓)는 **등락 전용**이다 — 드리프트 부호는 등락이 아니므로 색을 쓰지 않는다.
        assert "clsOf(" not in card and "wonSpan(" not in card
        sensor = _js_function_body(html, "pfReconcileNote")
        for key in ("missing_from_snapshot", "unexpected_in_snapshot", "journal_anomalies"):
            assert key in sensor, f"정합 센서 표기가 {key} 를 열거하지 않는다"
        # 집중도 카드는 분자가 어느 사다리 단에서 왔는지 말해야 한다(비중의 기준 은폐 금지).
        assert "c.source" in _js_function_body(html, "pfConcentrationCard")

    def test_desk_portfolio_view_consumes_the_composition_advice_block(self, client):
        """DK-5: ``composition_advice`` 생산자를 화면이 실제로 읽는지(§3-O 생산자→소비자).

        읽는 키가 실제로 생산되는지는 위 reader 테스트가 잠그고, 여기서는 **소비 배선**과
        표시 규약(권한 라벨·게이지 금지·포맷터 SSOT)을 고정한다."""
        html = client.get("/desk").text

        assert "pfCompositionCard(pf)" in _js_function_body(html, "renderPortfolio")
        card = _js_function_body(html, "pfCompositionCard")
        assert "pf.composition_advice" in card
        assert "execution_authority" in card and "advisory_note" in card
        assert "blankBlock(" in card, "구성 조언 결손 시 사유를 낼 경로가 없다"
        assert "return '';" not in _js_own_body(html, "pfCompositionCard"), "카드가 사유 없이 사라진다"
        # 하위 블록이 payload 의 사유·문구를 그대로 인용한다(화면이 자기 임계·문구를 만들지 않는다).
        for name, keys in (
            ("pfCompConstraints", ("over_cap_rows", "near_cap_rows", "concentrated_sum_pct",
                                   "single_name_cap_pct", "contract_note", "blank_reason")),
            ("pfCompSectors", ("convention_note", "weight_pct", "blank_reason")),
            ("pfCompEqualWeight", ("equal_weight_frac", "deviation_pp", "mode", "blank_reason")),
            # 후보 행 렌더는 pfSlateRow 로 분리됐다(근거 축·섹터·보류를 함께 그린다).
            ("pfCompScreen", ("blank_reason", "deferred", "notes")),
            ("pfSlateRow", ("rank", "score", "evidence")),
        ):
            body = _js_function_body(html, name)
            for key in keys:
                assert key in body, f"{name} 이 {key} 를 소비하지 않는다"
        # 관례선·캡 수치를 화면이 하드코딩하면 계약이 바뀔 때 화면만 옛말을 한다.
        for literal in ("20~25", "0.8", "40%'"):
            assert literal not in _js_own_body(html, "pfCompSectors"), literal
        # 표기 SSOT: 새 숫자는 포맷터를 통과한다(toFixed 직행 금지 — csBar 의 CSS 폭은 예외).
        for name in ("pfCompConstraints", "pfCompSectors", "pfCompEqualWeight", "pfCompScreen",
                     "pfSlateRow", "pfSlateSectorText", "pfEvidenceLine", "pfEvAxisText",
                     "pfCompEvidence"):
            assert "toFixed(" not in _js_function_body(html, name), name
        # 게이지·도넛 금지(owner 표시 규약) — 막대는 기존 csBar 하나를 재사용한다.
        assert "csBar(" in _js_function_body(html, "pfCompSectors")
        assert "conic-gradient" not in card and "canvas" not in card

    def test_desk_portfolio_view_can_admit_and_remove_targets(self, client):
        """KP-3b: 편입/제거 경로가 화면에 실제로 있고, 원장이 아니라 **job 라우트**를 부른다.

        ①목표 카드가 레일에 배치 ②목표 목록·대기 요청·실패 사유를 전부 소비 ③제거 사유 선택지는
        서버가 내려준 계약 어휘(``remove_reason_options``) ④분석 화면 편입 버튼이 분석 revision 을
        근거로 실어 보낸다 ⑤사유 없이 카드가 사라지지 않는다."""
        html = client.get("/desk").text

        assert "pfTargetsCard(pf)" in html, "포트폴리오 레일에 목표 카드가 배치되지 않았다"
        card = _js_function_body(html, "pfTargetsCard")
        assert "pf.targets" in card and "pf.pending_jobs" in card
        for key in ("target_weight_frac", "added_date", "admission", "reason_labels"):
            assert key in card, f"목표 카드가 {key} 를 소비하지 않는다"
        assert "remove_reason_options" in card, "제거 사유를 화면이 하드코딩하고 있다(원장 어휘 이탈)"
        assert "recent_failures" in card, "실패한 요청이 화면에서 사라진다"
        assert "blankBlock(" in card and "return '';" not in _js_own_body(html, "pfTargetsCard")

        post = _js_function_body(html, "pfPostJob")
        assert "/api/portfolio/jobs" in post, "편입/제거가 job 라우트를 부르지 않는다"
        remove = _js_function_body(html, "removeTarget")
        assert "kind:'REMOVE'" in remove and "reason_codes" in remove
        assert "if(!reason)" in remove, "사유 없이도 제거 요청이 나간다"
        # KP-5a 이후 편입은 2단계다: 버튼 = 계획 폼 열기 · 제출 = 요청 생성(계획 동봉).
        opener = _js_function_body(html, "admitToPortfolio")
        assert "pfThesisFormHtml(" in opener, "편입 버튼이 계획 폼을 열지 않는다"
        assert "kind:'ADMIT'" not in opener, "계획을 받기 전에 편입 요청이 나간다"
        admit = _js_function_body(html, "submitAdmission")
        assert "kind:'ADMIT'" in admit and "an.revision" in admit
        assert "exit_thesis" in admit, "편입 요청이 계획을 싣지 않는다"
        # 분석 화면 액션에 편입 버튼이 배선돼 있고, 편입됨/대기 상태를 구분해 말한다.
        assert "admitButtonHtml(code, an)" in html
        button = _js_function_body(html, "admitButtonHtml")
        assert "편입됨" in button and "대기" in button

    def test_desk_admission_requires_an_exit_thesis_before_it_can_be_submitted(self, client):
        """KP-5a: 편입 = 계획 작성 → 제출. 계획 없는 편입 경로가 화면에 남아 있지 않다.

        ①분석 화면에 계획 폼 자리와 여는 경로 ②필수 4항목이 폼에 있고 미입력이면 요청을 만들지
        않는다 ③도달 행동 어휘·기본값·기한 프리필은 **서버 값**(화면 하드코딩 금지) ④목표 표가
        계획을 표시하고 계획 없는 구 목표는 사유를 낸다 ⑤대기 중 편입 요청의 계획도 보인다."""
        html = client.get("/desk").text

        # ① 폼 자리 + 여는 경로(+ 화면 재렌더 시 유령 상태로 남지 않는다)
        assert 'id="pfAdmitForm"' in html, "편입 계획 폼 자리가 분석 화면에 없다"
        assert "pfCloseThesisForm()" in _js_function_body(html, "openAnalysis")
        assert "window.submitAdmission=submitAdmission" in html
        assert "window.pfCloseThesisForm=pfCloseThesisForm" in html

        # ② 필수 4항목 + 미입력 거부(사유와 함께)
        form = _js_function_body(html, "pfThesisFormHtml")
        for field in ("axtPrice", "axtAction", "axtThesis", "axtInval", "axtHorizon"):
            assert field in form, f"계획 폼에 {field} 입력이 없다"
        reader = _js_function_body(html, "pfReadThesisForm")
        for guard in ("익절 목표가", "도달 시 행동", "편입 논지", "무효화 조건"):
            assert guard in reader, f"{guard} 미입력이 사유 없이 통과한다"
        assert "target_price_krw" in reader and "invalidation_note" in reader
        submit = _js_function_body(html, "submitAdmission")
        assert "read.error" in submit, "검증 실패에도 요청이 나간다"
        assert "pfAdmissionBlocker(code)" in submit, "시장별 판독 불가 원장 위에서도 편입이 나간다"

        # ③ 어휘·기본값·상한은 서버가 내려준 값
        assert "exit_action_options" in form, "도달 행동 어휘를 화면이 하드코딩했다"
        assert "default_exit_action" in form, "기본 행동을 화면이 리터럴로 골랐다"
        assert "default_review_horizon_days" in form and "thesis_note_max_chars" in form
        assert "TRIM_TO_HALF" not in form and "FULL_EXIT" not in form, (
            "계약 어휘 리터럴이 화면에 박혀 있다"
        )
        assert "blankBlock(" in form, "어휘 결손 시 사유 없이 폼이 사라진다"

        # ④ 목표 표의 계획 열 + 계획 없는 구 목표의 정직 표기
        card = _js_function_body(html, "pfTargetsCard")
        assert "pfThesisCell(r)" in card, "목표 표에 퇴출 계획 열이 없다"
        cell = _js_function_body(html, "pfThesisCell")
        for key in ("target_price_krw", "distance_to_target_pct", "target_action_label",
                    "review_due_date", "invalidation_note"):
            assert key in cell, f"계획 셀이 {key} 를 소비하지 않는다"
        assert "exit_thesis_blank_reason" in cell, "계획 없는 목표가 빈칸으로 남는다"
        assert "distance_blank_reason" in cell, "거리 결손 사유를 화면이 버린다"

        # ⑤ 큐에 있는 편입 요청의 계획
        assert "j.exit_thesis" in card, "대기 중 편입 요청의 계획이 화면에서 사라진다"

    def test_desk_portfolio_view_can_retarget_a_target_weight(self, client):
        """KP-3b 잔여: 목표 비중 변경(RETARGET)이 화면에 실제로 있고 방향별 근거를 실어 보낸다.

        ①목표 표에 비중 변경 컨트롤(입력 격자는 서버가 내려준 값) ②증액은 저장된 분석 revision 을
        자동 동봉하고 분석이 없으면 사유와 함께 막는다 ③감축은 원장 어휘의 사유 선택이 필수
        ④무변화·캡 초과는 요청을 만들지 않는다 ⑤kind 라벨이 한 곳에서 나온다(RETARGET 이 "제거"로
        보이는 사고 차단)."""
        html = client.get("/desk").text

        card = _js_function_body(html, "pfTargetsCard")
        assert "retargetTarget(" in card, "목표 표에 비중 변경 경로가 없다"
        for key in ("retarget_step_frac", "retarget_min_weight_frac", "single_name_cap_frac"):
            assert key in card, f"입력 격자가 서버 값 {key} 를 쓰지 않는다(화면 하드코딩)"
        assert "findAnalysis(" in card and "증액 불가" in card, "분석 부재를 사유 없이 감춘다"

        fn = _js_function_body(html, "retargetTarget")
        assert "kind:'RETARGET'" in fn and "target_weight_frac" in fn
        assert "analysis_revision" in fn and "an.revision" in fn, "증액 근거를 안 싣는다"
        assert "reason_codes" in fn and "감축 사유를 선택" in fn, "사유 없이 감축 요청이 나간다"
        assert "변경 없는 재목표" in fn, "현재 비중과 같은 값도 요청으로 나간다"
        assert "단일종목 캡" in fn, "캡 초과를 화면이 그대로 보낸다"
        assert "pfAdmissionBlocker(symbol)" in fn, "시장별 판독 불가 원장 위에서도 변경 요청이 나간다"
        assert "window.retargetTarget=retargetTarget" in html, "onclick 핸들러가 전역에 없다"
        # 대기 중 요청이 어떤 비중으로 갈지, 그리고 이미 편입된 종목의 대기 요청도 숨기지 않는다.
        assert "j.target_weight_frac" in card, "대기 중 비중 변경의 요청 값이 화면에서 사라진다"
        assert "pfJobChip(queued)" in _js_function_body(html, "admitButtonHtml"), (
            "편입됨 배지가 대기 중 요청을 감춘다"
        )
        # kind 라벨 SSOT — 칩·대기 목록·실패 목록·분석 버튼이 각자 문자열을 들지 않는다.
        assert "'편입':'제거'" not in html, "kind 라벨이 아직 2분기로 하드코딩돼 있다"
        label = _js_function_body(html, "pfKindLabel")
        assert "RETARGET" in label and "비중 변경" in label

    def test_desk_admission_ui_never_traps_the_operator_or_trusts_a_broken_ledger(
        self, client,
    ):
        """적대검수 수리분의 화면 계약(CR-4·CR-10·CR-11·NIT).

        ①중단된 요청(stalled)이 버튼을 영구 봉쇄하지 않는다 ②목표 원장 판독 불가를 "편입 가능"으로
        보여주지 않는다(단 MISSING = 첫 편입 상태는 허용) ③onclick 문자열 주입 차단(esc 가 작은
        따옴표까지) ④더블클릭 in-flight 가드."""
        html = client.get("/desk").text

        # ③ esc() 가 ' 를 &#39; 로 — onclick="fn('...')" 자리에 값이 그대로 들어간다.
        assert "&#39;" in _js_function_body(html, "esc")
        # ① stalled 를 읽어 봉쇄를 푸는 경로
        button = _js_function_body(html, "admitButtonHtml")
        assert "job.stalled" in button and "중단된 요청" in button
        card = _js_function_body(html, "pfTargetsCard")
        assert "stall_reason" in card, "중단 의심 사유를 화면이 읽지 않는다"
        assert "job.stalled" in card, "중단된 요청에서도 제거 UI 를 되돌려주지 않는다"
        chip = _js_function_body(html, "pfJobChip")
        assert "워커 미가동 의심" in chip and "age_seconds" in _js_function_body(html, "pfJobAgeText")
        # ② 판독 불가 봉쇄 — MISSING 은 통과시켜야 첫 편입이 가능하다.
        blocker = _js_function_body(html, "pfAdmissionBlocker")
        assert "PRESENT" in blocker and "MISSING" in blocker
        assert "pfAdmissionBlocker(code)" in _js_function_body(html, "admitToPortfolio")
        assert "pfAdmissionBlocker(symbol)" in _js_function_body(html, "removeTarget")
        # ④ 같은 요청 2건이 나가지 않는다
        assert "_pfJobBusy" in _js_function_body(html, "pfPostJob")

    def test_desk_watchlist_view_shows_and_edits_the_classification(self, client):
        """SC-5 A: ``classification`` 은 계약에 있는데 데스크가 읽지도 쓰지도 않았다(소비 0).

        ①관심종목 표가 분류를 표시하고 ②셀렉트로 변경 요청을 보내며 ③어휘는 **서버가 내려준 것**
        ④분류별 필터/그룹 정렬이 있고 ⑤어휘를 못 받은 상태에서 임의 코드를 만들지 않는다."""
        html = client.get("/desk").text

        watch = _js_function_body(html, "renderWatch")
        assert "wlClassSelectHtml(r)" in watch, "관심종목 표에 분류 열이 없다"
        assert "wlActionSelectHtml(r)" in watch, "기업 가설과 현재 행동이 분리되지 않았다"
        assert "wlFilterChips(all)" in watch, "분류별 필터가 없다"
        assert "wlClassOrder(" in watch, "분류별 그룹 정렬이 없다"
        assert "blankBlock(" in watch and "return '';" not in _js_own_body(html, "renderWatch")

        sel = _js_function_body(html, "wlClassSelectHtml")
        assert "_WLC.options" in sel, "화면이 분류 어휘를 하드코딩하고 있다(계약 어휘 이탈)"
        assert "setWatchClass(" in sel and "분류 없음" in sel
        # 어휘 밖 코드(구 레코드)를 셀렉트가 조용히 바꿔치기하지 않는다.
        assert "known" in sel

        loader = _js_function_body(html, "loadClassifications")
        assert "/api/watchlist/classifications" in loader
        assert "loadClassifications();" in _js_function_body(html, "boot")
        # ⑤ 오류 body 를 어휘로 받아들이면 셀렉트만 조용히 사라지고 사유가 화면에 없다(§3-O②).
        assert "x.st!==200" in loader and "options instanceof Array" in loader
        assert "_WLC_ERR" in loader and "_WLC_ERR" in watch

        setter = _js_function_body(html, "setWatchClass")
        assert "/api/watchlist/classify" in setter
        assert "refreshSnap" in setter, "낙관적 렌더 — 원장 반영을 확인하지 않는다"
        assert "window.setWatchClass=setWatchClass" in html
        action_setter = _js_function_body(html, "setWatchAction")
        assert "/api/watchlist/action" in action_setter
        assert "window.setWatchAction=setWatchAction" in html
        assert "window.wlFilter=wlFilter" in html

    def test_desk_core_screen_rows_link_analysis_and_watchlist(self, client):
        """SC-5 B: 발굴(core 스크린) → 분석 → 편입 동선이 행에서 직결된다.

        ①행에 분석/관심 액션 ②분석 정본 유무를 화면이 구분해 말한다 ③관심 등록이 core 기본
        분류를 **서버 값으로** 스탬프한다 ④이미 관심이면 중복 등록 버튼 대신 현재 분류를 보여준다
        ⑤이 카드는 여전히 편입 요청을 만들지 않는다(편입은 분석 화면 KP-3b 하나)."""
        html = client.get("/desk").text

        assert "csRowActions(r.symbol" in html, "core 스크린 행에 선별 액션이 없다"
        actions = _js_function_body(html, "csRowActions")
        assert "findAnalysis(" in actions and "분석 보기" in actions and "분석 요청" in actions
        assert "findWatch(" in actions, "이미 관심인지 화면이 확인하지 않는다"
        assert "_WLC&&_WLC.core_screen_default" in actions, "분류 코드를 화면이 하드코딩했다"
        assert "watchAdd(" in actions and "openAnalysis(" in actions
        # 편입 경로는 늘어나지 않는다 — 이 카드에서 job 을 만들지 않는다.
        assert "/api/portfolio/jobs" not in actions and "admitToPortfolio" not in actions
        add = _js_function_body(html, "watchAdd")
        assert "body.classification=classification" in add
        assert "body.action_state=_WLC.core_screen_action_default" in add
        assert "refreshSnap" in add, "등록 반영을 스냅샷으로 확인하지 않는다"

    def test_desk_scan_view_points_at_the_long_horizon_lane(self, client):
        """SC-5 C: 스캔 후보(단타) 화면이 장기 축의 존재를 말하고 그 자리로 보낸다.

        단타 표 자체는 무변경이고, 배너 숫자는 실제 ``/api/core_screen`` 값이다(결손이면 사유)."""
        html = client.get("/desk").text

        scan = _js_function_body(html, "renderScan")
        assert "coreScreenBanner()" in scan, "장기 축 배너가 스캔 화면에 없다"
        assert "loadCoreScreen()" in scan, "배너가 실데이터 없이 그려진다"
        banner = _js_function_body(html, "coreScreenBanner")
        assert "_CS.blank_reason" in banner, "스냅샷 결손을 사유 없이 감춘다"
        assert "gotoCoreScreen()" in banner
        goto = _js_function_body(html, "gotoCoreScreen")
        assert "nav('portfolio')" in goto and "csCardAnchor" in goto
        assert "'csCardAnchor'" in _js_function_body(html, "csCard"), "스크롤 앵커가 카드에 없다"
        loader = _js_function_body(html, "loadCoreScreen")
        assert "/api/core_screen" in loader

    def test_desk_scan_separates_kr_and_us_and_routes_market_identity(self, client):
        html = client.get("/desk").text
        scan = _js_function_body(html, "renderScan")
        assert "scanTabsHtml(cand,us)" in scan
        # W13 C1: 시장 선택 상태는 화면 전용 전역이 아니라 한 저장소(viewMarket)다.
        assert "viewMarket('scan')==='US'" in scan and "_US_SCAN" in scan
        tabs = _js_function_body(html, "scanTabsHtml")
        assert "marketTabs('scan'" in tabs
        # 값이 0 인 시장도 탭이 남아 사유를 말한다(탭 소멸 = 그 시장이 없다는 오독).
        assert "reason:(kr&&!kr.count)" in tabs and "reason:(us&&!us.count)" in tabs
        assert "국장" in html and "미장" in html
        us_rows = _js_function_body(html, "usScanRowsHtml")
        assert "watchAdd(" in us_rows and "'US'" in us_rows
        assert "openUsCandidate(" in us_rows
        assert "_mkts[code]='US'" in _js_function_body(html, "openUsCandidate")
        # 시장 탭 핸들러도 한 개다(구 scanTab·autoTab 두 벌 폐기).
        assert "window.marketTab=marketTab" in html
        assert "function scanTab(" not in html and "function autoTab(" not in html

    def test_desk_scan_groups_candidates_by_kind_and_shows_both_horizon_scores(self, client):
        """DK-18 S6-②: 국장 스캔이 173건 평면 표 하나였다 — 종류별 모아보기·2축 점수·전량 태그.

        ①칩 어휘는 화면이 지어내지 않고 생산자 3소스(intake_by_playbook·strategy_vocab·
        candidate_types)에서만 온다 ②칩은 표 입력만 거르고 스냅샷·원장·요청 마커를 만지지 않는다
        ③필터 결과 0건을 빈 표로 위장하지 않는다 ④표가 스캔 전략을 첫 태그로 잘라 버리지 않는다
        ⑤단타·스윙 점수가 미장 표와 같은 셀 포매터로 국장에도 뜬다."""
        html = client.get("/desk").text

        scan = _js_function_body(html, "renderScan")
        assert "scanFilterChips(items,s)" in scan, "종류별 모아보기 칩이 스캔 화면에 없다"
        assert "items.filter(candMatchesScanFilter)" in scan, "칩이 표 입력을 거르지 않는다"
        assert "candRowsHtml(shownItems)" in scan
        assert "선택한 종류에 해당하는 후보가 0건입니다" in scan, "필터 0건을 사유 없이 빈 표로 만든다"
        for header in ("<th>단타</th>", "<th>스윙</th>", '<th class="l">후보 유형</th>'):
            assert header in scan, f"국장 표에 {header} 컬럼이 없다(미장 표와 비대칭)"

        chips = _js_function_body(html, "scanFilterChips")
        assert "intake_by_playbook" in chips and "strategy_vocab" in chips
        assert "candTypes(it)" in chips and "candPlaybooks(it)" in chips
        # 필터는 화면 상태뿐 — 원장/요청 마커로 새는 경로가 없다.
        assert "fetch(" not in chips and "fetch(" not in _js_function_body(html, "scanFilter")
        assert "renderScan(SNAP)" in _js_function_body(html, "scanFilter")
        assert "window.scanFilter=scanFilter" in html, "칩 onclick 핸들러가 전역에 없다"

        rows = _js_function_body(html, "candRowsHtml")
        assert "candScanStrategies(it)" in rows and ".map(" in rows
        assert "fmtScore(it.intraday_potential_score)" in rows
        assert "fmtScore(it.swing_context_score)" in rows
        assert "candTypes(it)" in rows
        # 구 표시(첫 태그만) 회귀 금지
        assert "it.scan_strategies&&it.scan_strategies[0]" not in rows

        funnel = _js_function_body(html, "funnelCard")
        assert "intake_by_playbook" in funnel and "skipped_by_reason" in funnel
        # 키 부재를 0 건으로 강등하지 않는다(구 스냅샷과 진짜 0 을 구분).
        assert "intake_by_playbook 키가 없습니다" in funnel
        assert "skipped_by_reason 키가 없습니다" in funnel

    def test_desk_core_screen_card_shows_the_forward_decision_progress(self, client):
        """SC-5 D: "언제 방향을 말할 수 있나"를 카드 첫 화면이 말한다.

        분자는 등재일 수가 아니라 **월 환산 관측 수**여야 한다(§SC-2 판정 계약 2항 — 겹치는 21일
        창은 독립이 아니다). 화면이 임계 12를 자기 리터럴로 들지 않고 서버 값을 읽는다."""
        html = client.get("/desk").text

        assert "csForwardProgressCell(cs.forward)" in html, "판정 진행 셀이 카드에 없다"
        cell = _js_function_body(html, "csForwardProgressCell")
        assert "observed_monthly_observations" in cell
        assert "required_monthly_observations" in cell
        assert "primary_horizon_days" in cell
        assert "blank_reason" in cell, "forward 결손을 사유 없이 감춘다"

    def test_desk_drift_card_dates_the_holdings_not_the_targets(self, client):
        """F10: 카드 as-of = 보유 마크 시각. 목표 revision 시각은 별도 라벨(둘을 한 자리에 쓰지 않는다)."""
        html = client.get("/desk").text
        card = _js_function_body(html, "pfDriftCard")

        assert "d.holdings_asof" in card, "카드 as-of 가 여전히 목표 시각이다"
        assert "targets_asof_utc" in card, "목표 시각 라벨이 없다"
        assert "holdings_asof_caveat" in card, "마크 시각의 상한 caveat 를 화면이 삼킨다"
        assert "value_divergence_pct" in card and "unmarked_position_count" in card

    def test_desk_automation_toggle_owns_the_bot_process_lifetime(self, client):
        """owner 2026-08-03: 앱 기동 ≠ 자동매매. 화면 토글이 봇 수명을 소유하고, 상태는 두 축
        (봇 프로세스 · 신규 진입)으로 나뉘어 표시된다.

        생산자(``POST /api/control/bot``·``runner_alive``)를 만들어놓고 화면이 옛 엔드포인트를
        계속 부르면 ON 을 눌러도 봇은 뜨지 않는다(§3-O 생산자→소비자 배선)."""
        html = client.get("/desk").text

        toggle = _js_function_body(html, "autoToggle")
        assert "/api/control/bot" in toggle, "토글이 봇 수명 라우트를 부르지 않는다"
        assert "/api/control/pause" not in toggle, "구 진입-스위치 전용 배선 잔존 = 봇이 안 뜬다"
        assert "on:" in toggle                      # body 계약 = {on: bool}
        assert "_autoArm=false" in toggle           # ON 2단 확인 유지
        assert "runner_alive" in _js_function_body(html, "botAlive")
        assert "botAlive(" in _js_function_body(html, "renderStatus")
        # W13 C2: 자동매매 화면의 봇 생사는 서버 조립기(/api/auto status 블록)가 판정한 값을
        # 그대로 놓는다 — 그 판정의 소스는 renderStatus 와 같은 ``/api/control.runner_alive`` 다
        # (stockbot/surface/dashboard/auto_desk_reader.py::_status_block). 토글은 여전히 이 화면이 소유한다.
        status_block = _js_function_body(html, "autoStatusBody")
        assert "b.runner_alive" in status_block
        assert "autoToggleHtml()" in status_block
        assert "'/api/auto?market='" in _js_function_body(html, "loadAuto")
        # 낡은 서술 회귀 금지 — 이제 앱 토글이 봇을 끈다(앱 기동이 봇을 띄우지도 않는다).
        assert "앱을 꺼도" not in html
        assert "앱과 독립" not in html

    def test_desk_brief_cards_never_vanish_without_a_reason(self, client):
        """KP-4.5①: 브리핑 카드 조립 함수가 데이터 결손을 빈 문자열로 지워 없애지 않는다.

        카드가 통째로 사라지면 화면은 "그런 카드는 원래 없다"고 말하고 owner 는 데이터가 죽은 것을
        볼 방법이 없다(§3-O⑤ 숨김 금지). 조기 ``return ''`` 이 다시 들어오는 회귀를 함수 본문 단위로
        막는다 — 야간 2종의 시간대 게이트는 renderBrief 의 isNightWindow() 소관이라 카드 안에서
        시간대를 이유로 사라지는 경로가 있으면 그것도 이 게이트에 걸린다."""
        html = client.get("/desk").text
        for fn in (
            "nightMarketCard", "nightQuotesCard", "raceBoardCard",
            "calendarCard", "macroCard", "funnelCard",
        ):
            assert "return '';" not in _js_own_body(html, fn), f"{fn} 이 사유 없이 카드를 지운다"
            assert "blankBlock(" in _js_function_body(html, fn), f"{fn} 에 정직 blank 경로가 없다"
        # 섹터 카드의 sector_flow 하위 블록도 rows=0 이면 사유를 낸다(구 코드는 조용히 지웠다).
        assert "sf.blank_reason" in _js_function_body(html, "sectorCard")

    def test_desk_report_panels_never_vanish_without_a_reason(self, client):
        """KP-4.5① 변종(2026-08-04): 종목분석 리포트의 rows=0 무사유 소멸 2곳을 같은 규약으로 잠근다.

        브리핑 카드와 달리 이 둘은 '카드 안의 표'라, 구 코드는 ``return ''``/조용한 if 로 표를 통째로
        지웠다 — 화면은 "이 종목엔 원래 신용잔고·수급 표가 없다"고 말하게 된다. 사유는 producer 가
        evidence 에 적어 둔 문자열(``full.section_blank_reasons``)과 등급(``section_health``)에서만
        온다(화면이 사유를 지어내지 않는다)."""
        html = client.get("/desk").text

        assert "return '';" not in _js_own_body(html, "creditPanel"), "신용잔고 표가 사유 없이 사라진다"
        credit = _js_function_body(html, "creditPanel")
        assert "anlBlankBlock(" in credit and "credit_balance" in credit
        flows = _js_function_body(html, "flowShortPanels")
        for key in ("investor_flow", "short_flow"):
            assert f"anlBlankBlock(f, '{key}'" in flows, f"{key} 결손이 사유 없이 감춰진다"
        # 사유·등급 판독기는 producer 계약 키를 그대로 읽는다.
        reason_fn = _js_function_body(html, "anlSectionReason")
        assert "section_blank_reasons" in reason_fn
        assert "section_health" in _js_function_body(html, "anlSectionHealth")

    def test_desk_shows_four_level_data_freshness_instead_of_a_binary(self, client):
        """KP-4.5⑥: 상태바·시스템 화면이 파일 판독 결과가 아니라 **신선도 4단**을 말한다.

        구 코드는 ``data_status``(=파일이 읽혔나)를 그대로 "데이터 live" 로 찍어, 봇이 멈춰 며칠 묵은
        스냅샷도 실시간이라고 말했다. 등급 판정은 서버(dashboard.surface_reader)가 소유하고 화면은
        표기만 한다 — 임계를 두 곳에서 세면 배지와 알림이 다른 말을 한다."""
        html = client.get("/desk").text

        status = _js_function_body(html, "renderStatus")
        assert "freshBadgeHtml(s)" in status, "상태바가 신선도 배지를 쓰지 않는다"
        assert "s.data_status" not in status, "상태바가 아직 파일 판독 결과를 데이터 상태로 찍는다"
        fresh = _js_function_body(html, "freshOf")
        assert "data_freshness" in fresh
        for level in ("LIVE", "FALLBACK", "DEGRADED", "STALE", "OFFLINE", "BROKEN"):
            assert level in html, f"신선도 등급 {level} 이 화면 어휘에 없다"
        card = _js_function_body(html, "freshnessCard")
        for key in ("fallbacks", "broken_sections", "stale_sections", "unsupported_sections",
                    "age_minutes", "reason"):
            assert key in card, f"신선도 카드가 {key} 를 소비하지 않는다"
        assert "freshnessCard(s)" in _js_function_body(html, "renderSystem")
        # 관심종목 '현재가'가 마지막 관측값이면 셀이 그 사실을 말한다(조용한 폴백 금지).
        tag = _js_function_body(html, "wlPriceStaleTag")
        assert "current_price_stale" in tag and "current_price_age_min" in tag
        assert "wlPriceStaleTag(r)" in _js_function_body(html, "renderWatch")

    def test_desk_consumes_the_alerts_route(self, client):
        """KP-4.4: 생산자만 있고 소비자가 0 이던 ``/api/alerts`` 배선(§3-O)."""
        html = client.get("/desk").text
        assert "/api/alerts" in _js_function_body(html, "loadAlerts")
        card = _js_function_body(html, "alertsCard")
        for key in ("severity", "code", "detail"):
            assert key in card, f"알림 카드가 {key} 를 읽지 않는다"
        # 0건은 "위험 없음"이 아니라 "판정 가능한 범위 안에서 0건"이라고 말한다.
        assert "판정 범위" in card
        assert "return '';" not in _js_own_body(html, "alertsCard")
        assert "alertsCard()" in _js_function_body(html, "renderSystem")

    def test_desk_consumes_the_observation_history_route(self, client):
        """KP-4.4 + W13 C2: '왜 못 샀나' 원장이 화면에 없던 상태를 닫는다(진입 0 인 날의 유일한
        설명 축).

        C2 정정: 화면이 ``/api/observation_history`` 를 직접 부르던 자리는 서버 조립기
        (``GET /api/auto`` → ``why_not`` 블록, dashboard/auto_desk_reader.py::_why_not_block)로
        옮겼다. 국장(관찰 이력)과 미장(거부 원장)이 **같은 열**로 정규화돼 한 렌더러가 두 시장을
        그린다 — 구 구현은 국장 전용 카드 하나뿐이라 미장은 이 축이 아예 없었다(인벤토리 §2).
        """
        html = client.get("/desk").text
        card = _js_function_body(html, "autoWhyNotBody")
        for key in ("rows", "reason", "would_trigger", "available_dates",
                    "counts_by_reason", "passes", "last_decision"):
            assert key in card, f"왜 못 샀나 블록이 {key} 를 읽지 않는다"
        assert "obsReasonKo(" in card, "사유 토큰 한글 통역이 빠졌다"
        assert "return '';" not in _js_own_body(html, "autoWhyNotBody")
        # 8블록 디스패치에 걸려 있고, 0건이어도 카드가 사라지지 않는다(emptyCard + 서버 사유).
        dispatch = _js_function_body(html, "autoBlockHtml")
        assert "autoWhyNotBody(" in dispatch
        assert "emptyCard(title, blk, asOf)" in _js_function_body(html, "autoBlockCard")
        # 보고 있는 거래일이 오늘이 아니면 **그 사실을 말한다**(날짜 은폐 금지).
        assert "오늘 아님" in card and "오늘 값이 아닙니다" in card
        # 사유 토큰 통역표는 계약 어휘와 같은 값이어야 한다(화면이 새 토큰을 발명하지 않는다).
        from stockbot.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS

        ko_map = html[html.index("var OBS_REASON_KO="):]
        ko_map = ko_map[: ko_map.index("};")]
        for token in ACTIVATION_CONDITIONS:
            assert f"{token}:" in ko_map, f"활성화 조건 {token} 의 한글 통역이 없다"
        for token in ("kill_switch_active", "operator_entry_pause", "symbol_blocked",
                      "external_position"):
            assert f"{token}:" in ko_map, f"하드 게이트 사유 {token} 의 한글 통역이 없다"

    def test_desk_has_a_us_market_rail_wired_to_its_routes(self, client):
        """KP-4.4: 북극성이 US +200% 인데 데스크에 미장 축이 0 이던 갭(라우트는 있고 소비자가 없었다).

        W13 C2 정정(흡수 완료): 미장 **전용 화면은 폐기**됐고 카드는 시장 탭으로 흩어졌다 —
        시장 맥락 5장 = 브리핑 US 탭 · 스캔/관심 = 시장 후보 US 탭 · 목표·장기 스크린·등급 정산 =
        포트폴리오 US 탭 · 봇 8블록 = 자동매매 US 탭. 구 구현은 같은 카드가 us 화면·auto US 탭·
        scan US 탭에 최대 3벌이었다(인벤토리 §2). 지켜야 할 사실은 "미장 축이 도달 가능하고
        라우트를 소비한다"이지 "미장 전용 화면이 있다"가 아니다."""
        html = client.get("/desk").text

        # 화면·렌더러 자체가 없다(도달 경로는 리다이렉트 + 시장 탭).
        assert 'id="v-us"' not in html
        assert "renderUs" not in html
        assert "us:'미장 종합(이관 예정)'" not in html
        nav_list = re.search(r"var NAV = \[([^\]]+)\]", html)
        assert nav_list is not None and "'us'" not in nav_list.group(1), "미장이 다시 레일 화면이 됐다"
        assert 'data-nav="us"' not in html
        # 구 링크·북마크(#us)는 죽지 않는다 — 자동매매 US 탭으로 간다.
        assert "var NAV_REDIRECT = {us:{view:'auto', market:'US'}};" in html
        assert "auto:['auto']" in html
        for route in ("/api/us/scan", "/api/us/shadow_perf"):
            assert route in _js_function_body(html, "loadUs"), f"미장 축이 {route} 를 안 부른다"
        # 흡수처 3곳이 실제로 그 카드를 그린다(카드가 어디에도 없는 상태가 되지 않는다).
        brief = _js_function_body(html, "renderBrief")
        for fn in ("usMarketCard(s)", "usContextCard(s)", "usVixTermCard()",
                   "usBreadthCard()", "usSectorEtfCard()"):
            assert fn in brief, f"브리핑 미장 탭에 {fn} 가 없다"
        portfolio = _js_function_body(html, "renderPortfolio")
        for fn in ("usScreenCard()", "pfUsTargetsCard(pf)", "w5bUsMeasurementCards()"):
            assert fn in portfolio, f"포트폴리오 미장 탭에 {fn} 가 없다"
        # 미장 스캔 표·관심종목 표의 소유자는 시장 후보 화면 하나다 — 구 usScanCard(같은 표 25행
        # 사본)·usWatchlistCard(같은 원장 5열 사본)는 흡수와 함께 폐기했다(호출부 0 = dead code).
        assert "usScanRowsHtml(" in _js_function_body(html, "renderScan")
        for gone in ("function usScanCard(", "function usWatchlistCard("):
            assert gone not in html, f"중복 미장 카드 {gone} 가 되살아났다"
        assert "usPerfCard()" in portfolio, "미장 shadow 성과 카드가 어느 화면에도 없다"
        # 표시 전용 — 미장 주문·시나리오 생성 경로가 화면에 생기지 않는다(us_flow 별도 트랙).
        assert "실행 권한 NONE" in html
        for fn in ("usPerfCard", "usContextCard", "usMarketCard"):
            assert "return '';" not in _js_own_body(html, fn), f"{fn} 이 사유 없이 카드를 지운다"
            assert "blankBlock(" in _js_function_body(html, fn), f"{fn} 에 정직 blank 경로가 없다"
        # 미국 시장 카드는 브리핑과 **같은 함수 하나**여야 한다(사본이 생기면 두 화면이 갈린다).
        assert html.count("\nfunction usMarketCard(") == 1

    def test_us_desk_consumes_watchlist_portfolio_and_auto_surface(self, client):
        """W13 C2: 미장 소비 경로가 시장 탭으로 옮겨진 뒤에도 각 축의 소비자가 살아 있는가."""
        html = client.get("/desk").text

        # 관심종목: 시장 칩 폐기 → 화면 시장 탭 하나가 시장을 소유한다(선택기 2개 금지).
        watch = _js_function_body(html, "renderWatch")
        assert "marketTabs('scan'" in watch, "관심종목이 화면 시장 탭을 쓰지 않는다"
        assert "wlOriginChips(" in watch
        assert "watchOriginHtml(r)" in watch
        assert "wlScopeChips" not in html, "구 시장 칩이 남아 시장 선택기가 둘이 됐다"
        origins = _js_function_body(html, "wlOriginChips")
        for label in ("자동 선별", "직접 등록"):
            assert label in origins
        for label in ("국장", "미장"):
            assert label not in origins, "출처 칩이 다시 시장을 판정한다"

        # 자동매매: KR/US 가 **같은 8블록**을 서버 계약 순서로 그린다.
        auto = _js_function_body(html, "renderAuto")
        assert "marketTabs('auto'" in auto
        assert "autoBlocksHtml(d, m)" in auto
        blocks = _js_function_body(html, "autoBlocksHtml")
        assert "d.block_order" in blocks, "화면이 블록 순서를 서버 대신 적어 두었다"
        # US 탭은 러너 기동·주문 버튼을 얻지 않는다(권한 NONE 을 화면이 말한다).
        status_block = _js_function_body(html, "autoStatusBody")
        assert "market==='KR'" in status_block and "autoToggleHtml()" in status_block
        assert "toggle_unsupported_reason" in status_block
        assert "실행 권한 NONE" in auto

    def test_us_axis_uses_the_western_color_convention(self, client):
        """미장 = 서양식(상승 초록·하락 빨강). 국장용 pct()/clsOf() 를 쓰면 색이 정반대 뜻이 된다."""
        html = client.get("/desk").text
        for fn in ("usMarketCard", "usContextCard", "usPerfCard"):
            body = _js_function_body(html, fn)
            assert "pct(" not in body.replace("usPct(", ""), f"{fn} 이 국장 색 함수 pct() 를 쓴다"
            assert "clsOf(" not in body, f"{fn} 이 국장 색 함수 clsOf() 를 쓴다"
        assert "usPct(" in _js_function_body(html, "usMarketCard")

    def test_desk_brief_consumes_kr_earnings_and_live_sector_index(self, client):
        """KP-4.4: 스냅샷에 실재하는데 화면이 한 번도 안 읽던 두 축의 소비 배선(§3-O 생산자→소비자).

        읽는 키는 실물 스냅샷 계약 그대로다 — kr_earnings.rows[{symbol,date,basis,n_samples}] ·
        kr_index_live.sectors.rows[{code,name,current,change,change_pct}]."""
        html = client.get("/desk").text
        cal = _js_function_body(html, "calendarCard")
        assert "s.kr_earnings" in cal and "x.basis==='statutory'" in cal
        assert "krSectorIndexBlock(s)" in _js_function_body(html, "sectorCard")
        sec = _js_function_body(html, "krSectorIndexBlock")
        for key in ("(s.kr_index_live||{}).sectors", "change_pct", "fetched_at_utc"):
            assert key in sec, f"업종지수 블록이 {key} 를 소비하지 않는다"

    def test_desk_consumes_index_change_plausibility_verdict(self, client):
        """KP-4.4c: 등락률 타당성 판정(producer = kis_index_realtime)의 **소비** 배선.

        생산자만 만들고 화면이 안 읽으면 지수 보드·업종 표는 계속 의심값을 사실처럼 띄운다
        (§3-O 생산자→소비자). 읽는 키는 실물 스냅샷 계약 그대로다 —
        kr_index_live.{index,kosdaq,sectors}.rows[].{suspect,suspect_reason}."""
        html = client.get("/desk").text

        # 소비부 = 통합 지수 보드의 행 렌더러(구 KPI 스트립 briefStrip/liveIdxCell 은 아틀라스 보드로
        # 대체되어 2026-08-23 삭제 — 판정 소비는 그 행 렌더러로 승계했다).
        assert "function briefStrip(" not in html and "function liveIdxCell(" not in html
        strip = _js_function_body(html, "atlasIndexRow")
        assert "row.suspect" in strip and "suspect_reason" in strip
        assert "검증 실패" in strip
        # 교차검증으로 재현된 큰 변동은 **수치를 그대로 띄우고** 주석만 단다(과검출 방지).
        assert "row.plausibility_note" in strip, "재현 확인 주석을 지수 보드가 읽지 않는다"
        assert "atlasIndexRow(x.name,x.row,'KR'" in _js_function_body(html, "atlasGlobalMarketCard")

        sec = _js_function_body(html, "krSectorIndexBlock")
        assert "r.suspect" in sec, "업종 표가 타당성 판정을 읽지 않는다"
        assert "!r.suspect" in sec, "검증 실패 행이 등락 순위에서 빠지지 않는다"
        assert "suspect_reason" in sec and "검증 실패" in sec
        assert "r.plausibility_note" in sec, "업종 표가 재현 확인 주석을 읽지 않는다"

    def test_desk_report_consumes_company_analysis_full_view(self, client, snapshot_path):
        """헤지펀드급 종목 리포트가 읽는 company_analysis.items[].full 계약이 /api/surface 로 흐른다.
        데스크 JS 는 이 정확한 키(full.identity/financial_periods/market_snapshot 등)를 소비한다 —
        producer→소비자 배선 계약(§3-O) 회귀 방지."""
        from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
        from stockbot.surface.surface_export import build_company_analysis_section
        from tests.unit.test_company_analysis import _analysis

        store_dir = snapshot_path.parent / "ca"
        CompanyAnalysisStore(store_dir).save(_analysis())
        section = build_company_analysis_section(store_dir)
        write_json(snapshot_path, _surface_doc(company_analysis=section))

        ca = client.get("/api/surface").json()["company_analysis"]
        assert ca["status"] == "VALID" and ca["count"] == 1
        full = ca["items"][0]["full"]
        assert full["identity"]["name"] == "삼성전자"
        assert full["financial_periods"][0]["eps"] == 5500.0
        assert full["market_snapshot"]["price"] == 70100.0  # 리포트 PER = price/eps 계산 입력

    def test_desk_explains_non_meaningful_per_instead_of_calling_it_uncomputed(self, client):
        report = _js_function_body(client.get("/desk").text, "renderAnlTab")

        assert "Number(val.eps)<=0" in report
        assert "N/M" in report
        assert "PER 의미 없음" in report
        assert "가격 또는 EPS 근거 부족" in report

    def test_quarter_chart_applies_each_financial_period_unit_before_scaling(self, client):
        """분기 차트와 표가 같은 금액을 본다.

        ``FinancialPeriod`` 값은 ``unit`` 배율을 동반한다. 표만 배율을 적용하고 차트가 원값을
        쓰면 unit=1_000_000 인 유효한 KR 분석에서 축·막대가 백만 배 작아진다. 함수 본문으로
        범위를 좁혀 다른 표 렌더러의 ``periodKRW`` 문자열에 기대어 거짓 통과하지 않게 한다.
        """
        body = _js_function_body(client.get("/desk").text, "drawQuarterSeries")

        assert "periodKRW(p,p.revenue)" in body
        assert "periodKRW(p,p.operating_profit)" in body
        assert "Number(p.revenue)" not in body
        assert "Number(p.operating_profit)" not in body

    def test_us_flow_and_governance_render_finra_sec_semantics_not_kr_labels(self, client):
        html = client.get("/desk").text
        flow = _js_function_body(html, "flowShortPanels")
        report = _js_function_body(html, "renderAnlTab")

        for token in (
            "r.short_qty", "r.short_volume_ratio_pct", "r.volume",
            "FINRA RegSHO", "거래소 전체 공매도량이 아님",
        ):
            assert token in flow
        assert "배선 예정(SU-4b)" not in flow

        assert "PREVIOUS_SEMIMONTHLY_SETTLEMENT" in report
        assert "직전 반월" in report
        assert "r.transaction_code" in report
        assert "r.transaction_price" in report
        assert "SEC Form 4" in report

    def test_us_ownership_capital_and_credit_render_their_actual_semantics(self, client):
        html = client.get("/desk").text
        report = _js_function_body(html, "renderAnlTab")
        credit = _js_function_body(html, "creditPanel")

        for token in (
            "institutional_ownership", "13F 분기 보유", "reported_shares",
            "repurchase_periods", "실제 자사주 매입", "dilution_proxies",
            "EPS 분모 희석 프록시",
        ):
            assert token in report
        assert "FINRA 시장 전체 aggregate" in credit
        assert "r.shares_vs_total_pct" in report
        assert "총수 대비 '+r.dilution_pct" not in report

    def test_us_business_and_disclosures_use_sec_provenance_links(self, client):
        html = client.get("/desk").text
        report = _js_function_body(html, "renderAnlTab")
        disc_card = _js_function_body(html, "discCardHtml")

        assert "b.source_url" in report
        assert "SEC 10-K Item 1 원문" in report
        # 공시 카드는 별도 함수(discCardHtml) — 요약 탭 밀도 개편 후에도 provenance 유지.
        assert "d.source_url" in disc_card
        assert "d.form_type" in disc_card or "d.form_type" in report
        assert "mkt==='US'" in report or "mkt!=='US'" in disc_card
        assert "dart.fss.or.kr" in disc_card  # KR fallback remains, but US selects source_url.

    def test_kr_supply_summary_reads_supply_snapshot_with_explicit_unit_conversion(self, client):
        html = client.get("/desk").text
        report = _js_function_body(html, "renderAnlTab")
        converter = _js_function_body(html, "supplyNetKRW")

        assert "supplyNetKRW(sup,'foreign_net_buy')" in report
        assert "supplyNetKRW(sup,'institution_net_buy')" in report
        assert "ms.foreign_net_buy_krw" not in report
        assert "ms.institution_net_buy_krw" not in report
        assert "supply.source_unit==='KIS_TR_PBMN'" in converter
        assert "value*1000000" in converter
        assert "supply.source_unit==='KRW'" in converter
        assert "return null" in converter

    def test_us_price_tab_is_positioning_not_fabricated_kr_flow(self, client):
        html = client.get("/desk").text
        tabs = _js_function_body(html, "anlTabsHtml")
        report = _js_function_body(html, "renderAnlTab")
        positioning = _js_function_body(html, "usPositioningPanel")

        assert "가격·포지셔닝" in tabs
        assert "if(pmkt==='US')" in report
        assert "usPositioningPanel(f)" in report
        assert "분기 보유 변화" in positioning
        assert "비교가능 제출기관" in positioning
        assert "공개시장 P/S" in positioning
        assert "다음 실적" in positioning
        assert "일별 외국인·기관 순매수" not in positioning
        assert "신용잔고" not in positioning
        assert "investor_flow" not in positioning
        assert "credit_balance" not in positioning

        evidence = _js_function_body(html, "renderAnlTab")
        assert "structuralAbsence={ownership:true,investor_flow:true,credit_balance:true}" in evidence
        assert "structuralAbsence[row[0]]&&row[1]==='UNSUPPORTED'" in evidence
        assert "!structuralAbsence[key]" in evidence

    def test_us_research_tab_hides_empty_or_unsupported_components(self, client):
        html = client.get("/desk").text
        panel = _js_function_body(html, "usResearchPanel")

        assert "['deep','심층 데이터']" in html
        assert "c.health==='LIVE'||c.health==='STALE'" in panel
        assert "Array.isArray(c.records)&&c.records.length" in panel
        assert "research-grid" in panel
        assert "값이 없어 카드를 만들지 않았습니다" in panel
        assert "상태·사유는 근거·품질 탭에 보존됩니다" in panel

    def test_us_peer_table_is_explicitly_usd_cap_only(self, client):
        peers = _js_function_body(client.get("/desk").text, "peersBlock")

        assert "p.currency==='USD'" in peers
        assert "r.market_cap_usd" in peers
        assert "fmtBigUSD" in peers
        assert "CAP_ONLY" in peers
        assert "NASDAQ 동일 산업" in peers


class TestStockAnalysisReadRoute:
    """GET /api/stock/analysis — 리포트 본문의 **유일한** 판독 경로(S13-3).

    표면 스냅샷의 ``company_analysis`` 항목이 요약행이 되면서 6탭 리포트 본문은 이 라우트가
    정본에서 읽는다. 부재·손상을 빈 객체로 위장하지 않는 것이 이 라우트 계약의 핵심이다.
    """

    @pytest.fixture
    def observe_dir(self, tmp_path):
        path = tmp_path / "analysis_observe"
        path.mkdir()
        return path

    @pytest.fixture
    def client(self, dirs, snapshot_path, observe_dir):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path, observe_dir=observe_dir,
        ))

    def _save(self, observe_dir):
        from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
        from tests.unit.test_company_analysis import _analysis

        analysis = _analysis()
        CompanyAnalysisStore(observe_dir).save(analysis)
        return analysis

    def test_returns_the_exact_durable_quick_and_full_views(self, client, observe_dir):
        analysis = self._save(observe_dir)

        body = client.get("/api/stock/analysis?symbol=005930&market=KR").json()

        assert body["ok"] is True
        assert body["source"] == "COMPANY_ANALYSIS_STORE"
        assert body["execution_authority"] == "RESEARCH_ONLY"
        assert (body["symbol"], body["market"]) == ("005930", "KR")
        assert body["analysis_id"] == analysis.analysis_id
        assert body["revision"] == analysis.revision
        assert body["evidence_set_id"] == analysis.evidence.evidence_set_id
        # 요약행에 없는 본문 축이 여기서 나온다 — 그것이 이 라우트의 존재 이유다.
        assert body["full"]["financial_periods"][0]["eps"] == 5500.0
        assert body["full"]["disclosures"][0]["receipt_no"] == "20260730000123"
        assert body["quick"]["identity"]["sector"] == "전기전자"
        # producer 와 같은 투영 SSOT 를 쓴다(형상 드리프트 0).
        from stockbot.surface.surface_export import build_company_analysis_section

        produced = json.loads(json.dumps(
            build_company_analysis_section(observe_dir)["items"][0], ensure_ascii=False,
        ))
        assert body["full"] == produced["full"] and body["quick"] == produced["quick"]

    def test_lowercase_market_is_normalised(self, client, observe_dir):
        self._save(observe_dir)
        assert client.get("/api/stock/analysis?symbol=005930&market=kr").json()["ok"] is True

    def test_missing_analysis_is_a_typed_404_not_an_empty_object(self, client, observe_dir):
        response = client.get("/api/stock/analysis?symbol=000660&market=KR")

        assert response.status_code == 404
        body = response.json()
        assert body["ok"] is False and body["error_code"] == "ANALYSIS_NOT_FOUND"
        assert body["error"] and body["symbol"] == "000660"
        assert "quick" not in body and "full" not in body

    def test_corrupt_analysis_is_a_typed_500_with_the_reason(self, client, observe_dir):
        from stockbot.shared.paths import company_analysis_dir

        target = company_analysis_dir(observe_dir)
        target.mkdir(parents=True, exist_ok=True)
        (target / "KR_005930.json").write_text("{broken", encoding="utf-8")

        response = client.get("/api/stock/analysis?symbol=005930&market=KR")

        assert response.status_code == 500
        body = response.json()
        assert body["error_code"] == "ANALYSIS_UNREADABLE" and body["error"]

    def test_unsupported_market_and_blank_symbol_are_rejected(self, client):
        blank = client.get("/api/stock/analysis?symbol=&market=KR")
        assert blank.status_code == 400 and blank.json()["error_code"] == "SYMBOL_REQUIRED"
        bad = client.get("/api/stock/analysis?symbol=005930&market=JP")
        assert bad.status_code == 400 and bad.json()["error_code"] == "MARKET_UNSUPPORTED"

    def test_route_is_read_only(self, client, observe_dir):
        self._save(observe_dir)
        assert client.post("/api/stock/analysis", json={"symbol": "005930"}).status_code == 405


class TestDeskLazyAnalysisBody:
    """데스크가 요약행 위에서 본문을 **지연 판독**하고 상태를 숨기지 않는지(§3-O⑤)."""

    def test_report_tabs_render_from_the_lazily_fetched_detail(self, client):
        body = _js_function_body(client.get("/desk").text, "anlTab")

        assert "ensureAnalysisDetail(code" in body, "탭이 본문 판독을 걸지 않는다"
        assert "renderAnlTab(k, det.row" in body, "탭이 요약행으로 리포트를 그린다"
        assert "drawQuarterSeries(det.row)" in body
        assert "정본 본문을 읽는 중" in body, "판독 중 상태가 없다(빈 탭 위장)"
        assert "읽지 못했습니다" in body and "retryAnalysisDetail" in body, "실패 사유·재시도가 없다"

    def test_detail_fetcher_targets_the_read_route_and_keeps_the_summary_context(self, client):
        body = _js_function_body(client.get("/desk").text, "ensureAnalysisDetail")

        assert "'/api/stock/analysis?symbol='" in body
        assert "marketOf(code)" in body
        assert "findAnalysis(code)||{}" in body, "요약행의 context(SC-4)를 버린다"
        assert "state:'ERROR'" in body, "실패를 상태로 남기지 않는다"

    def test_reanalysis_invalidates_the_cached_body(self, client):
        html = client.get("/desk").text

        assert "invalidateAnalysisDetail(code)" in _js_function_body(html, "pollAnalysis")
        # 스냅샷이 새 분석을 실어오면(잡 폴링을 안 거친 경로) 캐시된 옛 본문을 버린다 —
        # 헤더는 새 revision 인데 리포트는 옛 본문인 상태를 만들지 않는다.
        opened = _js_function_body(html, "openAnalysis")
        assert "_cachedDetail.rowId!==((an&&an.analysis_id)||null)" in opened
        assert "invalidateAnalysisDetail(code)" in opened

    def test_expected_analysis_id_comes_from_the_same_source_the_server_reads(self, client):
        html = client.get("/desk").text

        helper = _js_function_body(html, "analysisIdFor")
        assert "analysisDetailRow(code)" in helper and "findAnalysis(code)" in helper
        # 헬퍼 자신은 제외한다(도크 주석에 같은 어휘가 든다) — 실제 **전송자**만 검사 대상.
        senders = [
            name for name in re.findall(r"\nfunction (\w+)\(", html)
            if name != "analysisIdFor"
            and "expected_analysis_id:" in _js_function_body(html, name)
        ]
        assert senders, "expected_analysis_id 를 보내는 함수를 못 찾았다 — 셀렉터 확인"
        for name in senders:
            assert "analysisIdFor(code)" in _js_function_body(html, name), (
                f"{name} 이 서버가 읽지 않는 소스의 analysis_id 를 보낸다"
            )

    def test_lazy_detail_state_machine_runs_in_node_vm(self, tmp_path, client):
        """스텁 fetch 위에서 실제로 실행한다 — 문자열 검사로는 상태 전이를 알 수 없다.

        node 부재면 skip(없는 검증을 통과로 적지 않는다 — 원칙 G)."""
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 지연 판독 런타임 검증 미실행(거짓 통과 방지 skip)")

        html = client.get("/desk").text
        impl = "\n;\n".join([
            _js_var_src(html, "_anlDetail"),
            _js_var_src(html, "_anlDetailWaiters"),
            _js_function_src(html, "analysisDetailRow"),
            _js_function_src(html, "analysisIdFor"),
            _js_function_src(html, "_anlDetailSettle"),
            _js_function_src(html, "ensureAnalysisDetail"),
            _js_function_src(html, "invalidateAnalysisDetail"),
        ])
        src = tmp_path / "desk_lazy_case.js"
        src.write_text(
            _LAZY_ANALYSIS_VM_STUBS + "\n;\n" + impl + "\n;\n" + _LAZY_ANALYSIS_VM_CASE,
            encoding="utf-8",
        )
        driver = tmp_path / "run_lazy_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const res=vm.runInNewContext(fs.readFileSync(process.argv[2],'utf8'),"
            " vm.createContext({console}), {filename:'desk_lazy.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"지연 판독 런타임 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        assert out["fetchCount"] == 1, "같은 종목에 요청이 두 번 나갔다"
        assert out["url"].startswith("/api/stock/analysis?symbol=005930")
        assert out["loading"] == "LOADING"
        assert out["idWhileLoading"] == "summary-id", "판독 전에는 요약행 id 로 물러서야 한다"
        assert out["state"] == "READY" and out["cbCount"] == 2, "대기 콜백이 전부 깨어나지 않았다"
        assert out["keptContext"] == 3, "요약행의 SC-4 맥락이 사라졌다"
        assert out["bodyRows"] == 1 and out["eps"] == 5500.0, "정본 본문이 실리지 않았다"
        assert out["analysisId"] == "durable-id", "서버가 읽는 정본 id 를 쓰지 않는다"
        assert out["afterInvalidate"] is True
        assert out["idFallback"] == "summary-id"
        # 실패는 상태로 남는다(빈 리포트로 위장하지 않는다).
        assert out["errState"] == "ERROR" and "ANALYSIS_NOT_FOUND" in out["errText"]
        assert out["errCached"] == "ERROR" and out["fetchTotal"] == 2


def test_desk_inline_js_parses():
    """desk.html 인라인 JS 파싱 게이트(JS 깨지면 데스크 전체 백지인데 라우트 테스트는 green).
    node 있으면 실검사, 없으면 skip(없는 검증 표기 금지 — 원칙 G)."""
    import re
    import shutil
    import subprocess
    import tempfile

    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — desk JS 파싱 검증 미실행(거짓 통과 방지 skip)")
    html = (Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html").read_text(
        encoding="utf-8"
    )
    blocks = [b for b in re.findall(r"<script[^>]*>(.*?)</script>", html, re.S) if b.strip()]
    assert blocks, "desk.html 에 인라인 script 블록이 없다 — 셀렉터가 낡았는지 확인"
    with tempfile.NamedTemporaryFile("w", suffix=".js", encoding="utf-8", delete=False) as fh:
        fh.write("\n;\n".join(blocks))
        path = fh.name
    proc = subprocess.run([node, "--check", path], capture_output=True, text=True)
    assert proc.returncode == 0, f"desk.html 인라인 JS 구문 오류:\n{proc.stderr}"


class TestWatchlistAddRoute:
    """POST /api/watchlist/add — 삭제 라우트와 동형의 파일 경계 마커(action:"add" 는
    trade.infra.surface_intake ADD_WATCHLIST 경로가 소비). 데스크 하트 버튼의 실제 배선."""

    def test_add_writes_marker(self, client, dirs):
        state_dir, _ = dirs
        res = client.post("/api/watchlist/add", json={"symbol": "005930", "reason": "테스트"})
        assert res.status_code == 200 and res.json()["ok"] is True
        markers = list((state_dir / "watchlist_requests").glob("*.json"))
        assert len(markers) == 1
        payload = json.loads(markers[0].read_text(encoding="utf-8"))
        assert payload["action"] == "add" and payload["symbol"] == "005930"
        assert payload["schema_version"] == "watchlist_request.v1"

    def test_add_requires_symbol(self, client):
        res = client.post("/api/watchlist/add", json={})
        assert res.status_code == 400 and res.json()["ok"] is False

    def test_us_add_uses_isolated_us_request_partition(self, client, dirs):
        state_dir, _ = dirs

        res = client.post(
            "/api/watchlist/add",
            json={"symbol": "TSLA", "market": "US", "reason": "미장 추적"},
        )

        assert res.status_code == 200 and res.json()["market"] == "US"
        assert not list((state_dir / "watchlist_requests").glob("*.json"))
        marker = next((state_dir.parent / "us" / "state" / "watchlist_requests").glob("*.json"))
        payload = json.loads(marker.read_text(encoding="utf-8"))
        assert payload["symbol"] == "TSLA" and payload["market"] == "US"

        from stockbot.scenario.watchlist import WatchlistCurationStore
        from stockbot.shared.paths import watchlist_path
        from stockbot.surface.surface_intake import consume_watchlist_requests

        us_state = state_dir.parent / "us" / "state"
        assert consume_watchlist_requests(us_state, market="US", on_date="2026-08-09") == 1
        records = WatchlistCurationStore(watchlist_path(us_state)).load()
        assert records["TSLA"].active is True


def test_us_portfolio_job_uses_usd_and_isolated_queue(client, dirs):
    state_dir, _ = dirs

    res = client.post("/api/portfolio/jobs", json={
        "market": "US",
        "kind": "ADMIT",
        "symbol": "AAPL",
        "analysis_revision": "us-rev-1",
        "exit_thesis": {
            "target_price_usd": 245.0,
            "target_action": "TRIM_HALF",
            "thesis_note": "liquid breakout",
            "invalidation_note": "guidance cut",
            "review_horizon_days": 20,
        },
    })

    body = res.json()
    assert res.status_code == 200 and body["ok"] is True
    assert body["market"] == "US" and body["currency"] == "USD"
    assert body["execution_authority"] == "NONE"
    assert not list((state_dir / "portfolio_admission_jobs").glob("*.json"))
    marker = next(
        (state_dir.parent / "us" / "state" / "portfolio_admission_jobs").glob("*.json")
    )
    payload = json.loads(marker.read_text(encoding="utf-8"))
    assert payload["exit_thesis"]["target_price_usd"] == 245.0
    assert "target_price_krw" not in payload["exit_thesis"]

    portfolio = client.get("/api/portfolio").json()
    assert portfolio["us_targets"]["market"] == "US"
    assert portfolio["us_targets"]["currency"] == "USD"
    assert portfolio["us_targets"]["execution_authority"] == "NONE"


class TestWatchlistClassificationRoutes:
    """SC-5: 관심종목 분류 어휘 배급 + 변경 요청.

    계약(``WatchlistRecord.classification``·``set_classification``)은 있었는데 소비자가 0이었다 —
    화면이 쓰려면 ①어휘를 **서버가** 내려주고(화면 하드코딩 금지) ②변경이 요청 마커로 나가
    워커가 원장에 써야 한다. 대시보드는 여전히 원장에 직접 쓰지 않는다."""

    def test_vocabulary_comes_from_the_contract(self, client):
        from stockbot.shared.contracts.watchlist import (
            WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
            WATCHLIST_CLASSIFICATIONS,
        )

        body = client.get("/api/watchlist/classifications").json()

        assert {o["code"] for o in body["options"]} == set(WATCHLIST_CLASSIFICATIONS)
        assert all(o["label"] for o in body["options"])         # 라벨 없는 코드가 없다
        assert {o["code"] for o in body["action_options"]} == {
            "monitor", "setup_wait", "accumulating", "holding", "trimming", "reentry_wait",
        }
        assert body["max_length"] == 64                          # 스토어 계약과 같은 상한
        assert body["core_screen_default"] == WATCHLIST_CLASSIFICATION_CORE_ADMISSION
        assert client.post("/api/watchlist/classifications").status_code == 405

    def test_classify_writes_a_typed_marker(self, client, dirs):
        state_dir, _ = dirs
        res = client.post(
            "/api/watchlist/classify",
            json={"symbol": "005930", "classification": "theme_tracking"},
        )
        assert res.status_code == 200 and res.json()["ok"] is True

        markers = list((state_dir / "watchlist_requests").glob("*.json"))
        assert len(markers) == 1
        payload = json.loads(markers[0].read_text(encoding="utf-8"))
        assert payload["action"] == "SET_WATCHLIST_CLASSIFICATION"
        assert payload["symbol"] == "005930"
        assert payload["classification"] == "theme_tracking"
        assert payload["schema_version"] == "watchlist_request.v1"

    def test_classify_marker_is_applied_by_the_core_consumer(self, client, dirs):
        """생산자(라우트)→소비자(surface_intake) 관통 — 마커 형식만 맞추고 끝내지 않는다."""
        from stockbot.scenario.watchlist import WatchlistCurationStore
        from stockbot.shared.paths import watchlist_path
        from stockbot.surface.surface_intake import consume_watchlist_requests

        state_dir, _ = dirs
        client.post("/api/watchlist/add", json={"symbol": "005930"})
        consume_watchlist_requests(state_dir, on_date="2026-08-04")
        client.post(
            "/api/watchlist/classify",
            json={"symbol": "005930", "classification": "theme_tracking"},
        )

        assert consume_watchlist_requests(state_dir, on_date="2026-08-04") == 1

        records = WatchlistCurationStore(watchlist_path(state_dir)).load()
        assert records["005930"].classification == "theme_tracking"

    def test_action_marker_is_applied_without_overwriting_core_thesis(self, client, dirs):
        from stockbot.scenario.watchlist import WatchlistCurationStore
        from stockbot.shared.paths import watchlist_path
        from stockbot.surface.surface_intake import consume_watchlist_requests

        state_dir, _ = dirs
        client.post(
            "/api/watchlist/add",
            json={
                "symbol": "005930",
                "classification": "core_admission_candidate",
                "action_state": "monitor",
            },
        )
        consume_watchlist_requests(state_dir, on_date="2026-08-04")
        response = client.post(
            "/api/watchlist/action",
            json={"symbol": "005930", "action_state": "reentry_wait"},
        )
        assert response.status_code == 200
        assert consume_watchlist_requests(state_dir, on_date="2026-08-04") == 1

        record = WatchlistCurationStore(watchlist_path(state_dir)).load()["005930"]
        assert record.classification == "core_admission_candidate"
        assert record.action_state == "reentry_wait"

    def test_empty_classification_clears(self, client, dirs):
        state_dir, _ = dirs
        res = client.post("/api/watchlist/classify", json={"symbol": "005930", "classification": ""})

        assert res.status_code == 200 and res.json()["classification"] is None
        payload = json.loads(
            next((state_dir / "watchlist_requests").glob("*.json")).read_text(encoding="utf-8")
        )
        assert payload["classification"] is None

    def test_unknown_classification_is_rejected_not_persisted(self, client, dirs):
        """어휘 밖 코드는 400 — 화면이 임의 문자열을 원장에 밀어 넣으면 분류별 집계가 곧 거짓이 된다."""
        state_dir, _ = dirs
        res = client.post(
            "/api/watchlist/classify", json={"symbol": "005930", "classification": "아무거나"}
        )

        assert res.status_code == 400 and res.json()["ok"] is False
        assert "unknown classification" in res.json()["error"]
        assert not list((state_dir / "watchlist_requests").glob("*.json"))

    def test_classify_requires_symbol(self, client):
        res = client.post("/api/watchlist/classify", json={"classification": "theme_tracking"})
        assert res.status_code == 400 and res.json()["ok"] is False

    def test_add_carries_the_classification_stamp_in_one_marker(self, client, dirs):
        """core 스크린 등록 경로: 등록+분류가 **한 마커**로 나간다(순서 뒤집힘으로 분류가 유실되지 않게)."""
        state_dir, _ = dirs
        res = client.post(
            "/api/watchlist/add",
            json={
                "symbol": "005930",
                "classification": "core_admission_candidate",
                "action_state": "monitor",
            },
        )
        assert res.status_code == 200

        markers = list((state_dir / "watchlist_requests").glob("*.json"))
        assert len(markers) == 1
        payload = json.loads(markers[0].read_text(encoding="utf-8"))
        assert payload["action"] == "add"
        assert payload["classification"] == "core_admission_candidate"
        assert payload["action_state"] == "monitor"

    def test_add_rejects_an_unknown_classification(self, client, dirs):
        state_dir, _ = dirs
        res = client.post(
            "/api/watchlist/add", json={"symbol": "005930", "classification": "core_admission"}
        )

        assert res.status_code == 400
        assert not list((state_dir / "watchlist_requests").glob("*.json"))


class TestIndicesRoute:
    """GET /api/indices — KIS 지수 일봉 캐시(index_history_cache_path SSOT) 직독.
    마지막 완료 거래일 종가 + 등락률 + date(정직 as-of). 부재/손상 = null + blank_reason."""

    def test_indices_from_cache(self, client, dirs):
        state_dir, _ = dirs
        (state_dir / "kospi_index_history.json").write_text(json.dumps({
            "version": 1, "idx_name": "KOSPI", "provenance": {},
            "bars": {"20260727": [1.0, 2.0, 0.5, 6000.0], "20260728": [1.0, 2.0, 0.5, 6060.0]},
        }), encoding="utf-8")
        body = client.get("/api/indices").json()
        kospi = body["kospi"]
        assert kospi["close"] == 6060.0 and kospi["prev_close"] == 6000.0
        assert kospi["date"] == "2026-07-28"
        assert abs(kospi["change_pct"] - 1.0) < 1e-9
        # 코스닥 캐시는 없음 → null + 사유(0 위장 금지)
        assert body["kosdaq"]["close"] is None and body["kosdaq"]["blank_reason"]

    def test_indices_corrupt_cache_is_honest(self, client, dirs):
        state_dir, _ = dirs
        (state_dir / "kospi_index_history.json").write_text("{broken", encoding="utf-8")
        body = client.get("/api/indices").json()
        assert body["kospi"]["close"] is None and "손상" in body["kospi"]["blank_reason"]


class TestExternalPositionAnnotationRoute:
    """POST /api/position/annotation — 구 curses Desk `[M]` 입력의 웹 이관판(2026-08-01).

    identity 는 클라이언트 입력이 아니라 표면 스냅샷의 MANUAL_EXTERNAL lane 행에서 취한다(봇 보유·
    미관측 position 에 주석이 붙는 경로 차단). 저장은 로컬 원장 하나뿐이고 브로커·주문 경로는 없다.
    """

    _POSITION_ID = "external_pos_0123456789abcdef01234567"

    def _write_lane(self, snapshot_path: Path, *, ownership: str = "MANUAL_EXTERNAL") -> None:
        doc = _surface_doc()
        doc["positions"] = {
            "rows": [], "book_source": "shadow_book", "blank_reason": None, "error": None,
            "lanes": {
                "BOT_SHADOW": {"status": "SUPPORTED", "items": []},
                "MANUAL_EXTERNAL": {
                    "status": "LIVE",
                    "items": [{
                        "position_id": self._POSITION_ID, "trade_id": self._POSITION_ID,
                        "symbol": "005930", "ownership": ownership,
                        "execution_authority": "ADVISORY_ONLY",
                    }],
                    "blank_reason": None, "error": None,
                },
            },
        }
        write_json(snapshot_path, doc)

    def test_save_then_delete_round_trips_through_the_local_ledger(
        self, client, dirs, snapshot_path,
    ):
        state_dir, _ = dirs
        self._write_lane(snapshot_path)

        saved = client.post("/api/position/annotation", json={
            "position_id": self._POSITION_ID, "symbol": "005930",
            "thesis": "실적 개선 유지", "strategy_tag": "MANUAL_SWING",
            "stop": 60000, "target": "80000", "horizon": "2W",
        })
        body = saved.json()
        ledger = json.loads(
            (state_dir / "external_position_annotations.json").read_text(encoding="utf-8")
        )
        record = ledger["records"][self._POSITION_ID]

        assert saved.status_code == 200 and body["ok"] is True
        assert body["action"] == "UPSERT"
        assert body["annotation"]["thesis"] == "실적 개선 유지"
        assert body["snapshot_refresh"] == "PENDING_PRODUCER"
        assert record["stop"] == "60000" and record["target"] == "80000"
        assert "order" not in json.dumps(ledger).lower()

        removed = client.post("/api/position/annotation", json={
            "position_id": self._POSITION_ID, "symbol": "005930", "delete": True,
        })
        after = json.loads(
            (state_dir / "external_position_annotations.json").read_text(encoding="utf-8")
        )

        assert removed.status_code == 200 and removed.json()["action"] == "REMOVE"
        assert after["records"] == {}

    def test_unknown_or_bot_owned_position_is_refused_without_writing(
        self, client, dirs, snapshot_path,
    ):
        state_dir, _ = dirs
        self._write_lane(snapshot_path, ownership="BOT_SHADOW")

        wrong_lane = client.post("/api/position/annotation", json={
            "position_id": self._POSITION_ID, "symbol": "005930", "thesis": "봇 보유에 주석",
        })
        unknown = client.post("/api/position/annotation", json={
            "position_id": "external_pos_ffffffffffffffffffffffff", "symbol": "005930",
            "thesis": "미관측 포지션",
        })

        # lane 행은 존재하나 ownership 이 BOT_SHADOW → producer 계약이 거절(400).
        assert wrong_lane.status_code == 400 and "MANUAL_EXTERNAL" in wrong_lane.json()["error"]
        assert unknown.status_code == 404 and unknown.json()["ok"] is False
        assert not (state_dir / "external_position_annotations.json").exists()

    def test_missing_identity_or_thesis_is_rejected(self, client, dirs, snapshot_path):
        state_dir, _ = dirs
        self._write_lane(snapshot_path)

        no_identity = client.post("/api/position/annotation", json={"thesis": "메모"})
        no_thesis = client.post("/api/position/annotation", json={
            "position_id": self._POSITION_ID, "symbol": "005930", "stop": 60000,
        })

        assert no_identity.status_code == 400
        assert no_thesis.status_code == 400 and "thesis" in no_thesis.json()["error"]
        assert not (state_dir / "external_position_annotations.json").exists()

    def test_offline_snapshot_reports_the_reason_instead_of_saving(self, client, dirs):
        state_dir, _ = dirs
        res = client.post("/api/position/annotation", json={
            "position_id": self._POSITION_ID, "symbol": "005930", "thesis": "메모",
        })

        assert res.status_code == 404
        assert res.json()["error"]
        assert not (state_dir / "external_position_annotations.json").exists()


# ── KP-3d core 적립 원장 (/api/portfolio.core) ─────────────────────────────────────────
class TestPortfolioCoreBlock:
    """KP-3d: core 체결 원장·보유 스냅샷·리밸런스 영수증 직독(읽기만·재계산 0).

    화면 계약 3가지를 잠근다: ①core 보유가 드리프트·집중도 **분자에 합류** ②노출 거버너 상태가
    그대로 투영 ③core 원장을 화면이 **쓰지 않는다**(단일 writer = 러너 집행기).
    """

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        # KP-5c: 리뷰 카드가 SC-2 스크린 스냅샷을 읽으므로 observe 루트도 **격리**한다 —
        # 기본값(data/observe)이면 테스트가 실데이터에 의존한다.
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=Path(curve_path).parents[2] / "observe",
        ))

    def _body(self, dirs, snapshot_path, curve_path):
        return self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

    def _partition(self, dirs) -> Path:
        _state_dir, log_dir = dirs
        part = Path(log_dir) / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        return part

    def _write_core_fill(self, dirs, *, symbol="005930", qty=10, price=1_000.0):
        from stockbot.shared.contracts.core_book import (
            SIDE_BUY,
            CoreFill,
            append_core_fill,
            leg_cost_krw,
        )

        _state_dir, log_dir = dirs
        fill = CoreFill(
            symbol=symbol, side=SIDE_BUY, qty=qty, price_krw=price,
            cost_krw=leg_cost_krw(SIDE_BUY, qty * price),
            asof_utc="2026-08-04T05:00:00+00:00", trade_date="2026-08-04",
            reason="underweight_accumulate_to_target", mode="counterfactual",
        )
        append_core_fill(fill, ledger_dir=log_dir)
        return fill

    def test_no_core_ledger_says_waiting_not_broken(self, dirs, snapshot_path, curve_path):
        write_json(curve_path, _equity_ledger_doc())

        core = self._body(dirs, snapshot_path, curve_path)["core"]

        assert core["status"] in ("MISSING", "PRESENT")
        assert core["rows"] == [] and core["error"] is None
        assert core["blank_reason"] and "체결이 아직 없습니다" in core["blank_reason"]
        assert core["rebalance"]["available"] is False
        assert core["rebalance"]["blank_reason"]

    def test_core_holdings_are_projected_from_the_journal_without_writing(
        self, dirs, snapshot_path, curve_path,
    ):
        """스냅샷이 없고 저널만 있어도 보유를 보여주되 **파일은 만들지 않는다**(단일 writer 보존)."""
        from stockbot.shared.contracts.core_book import CORE_BOOK_MISSING, load_core_book

        _state_dir, log_dir = dirs
        write_json(curve_path, _equity_ledger_doc())
        fill = self._write_core_fill(dirs)

        core = self._body(dirs, snapshot_path, curve_path)["core"]

        assert core["status"] == "PRESENT"
        assert [row["symbol"] for row in core["rows"]] == ["005930"]
        assert core["rows"][0]["quantity"] == 10
        assert core["rows"][0]["price_basis"] == "COST"       # 라이브 마크 없음 = 취득가 정직 표기
        assert core["fill_count"] == 1
        assert core["recent_fills"][0]["symbol"] == fill.symbol
        assert any("뒤처져" in note for note in core["notes"])
        # 화면은 원장에 쓰지 않는다.
        assert load_core_book(mode="counterfactual", ledger_dir=log_dir).status == CORE_BOOK_MISSING

    def test_core_holdings_join_the_drift_numerator(self, dirs, snapshot_path, curve_path):
        """core 로 산 만큼은 드리프트에서 '보유'로 잡힌다 — 아니면 같은 종목을 또 사라고 말한다."""
        from stockbot.shared.contracts.portfolio_ledger import (
            PortfolioAdmission,
            PortfolioTarget,
            PortfolioTargetSet,
        )

        # 자본곡선 최신행에 종목별 분해가 없으면 reader 는 book+core 인메모리 산출 단으로 내려간다.
        write_json(curve_path, _equity_ledger_doc())
        self._write_core_fill(dirs, symbol="005930", qty=100, price=1_000.0)
        target_set = PortfolioTargetSet(
            revision=1, asof_utc="2026-08-03T00:00:00+00:00", mode="counterfactual",
            targets=(PortfolioTarget(
                symbol="005930", sleeve="CORE", target_weight_frac=0.04,
                admission=PortfolioAdmission(
                    source="COMPANY_ANALYSIS", asof_utc="2026-08-03T00:00:00+00:00",
                    analysis_revision="rev-1",
                ),
                added_date="2026-08-03", reason_codes=("core_accumulation",),
            ),),
        )
        write_json(self._partition(dirs) / "portfolio_targets.json", target_set.to_dict())

        body = self._body(dirs, snapshot_path, curve_path)
        row = next(r for r in body["drift"]["rows"] if r["symbol"] == "005930")

        assert row["current_frac"] > 0.0
        assert body["drift"]["holdings_source"] in ("SHADOW_BOOK_INMEMORY", "SURFACE_SNAPSHOT")

    def test_governor_receipt_is_projected_verbatim(self, dirs, snapshot_path, curve_path):
        write_json(curve_path, _equity_ledger_doc())
        write_json(self._partition(dirs) / "core_rebalance_status.json", {
            "schema": "core_rebalance_status.v1",
            "status": "NO_ACTION",
            "trade_date": "2026-08-04",
            "reason": "오늘 집행할 actionable 제안이 없다",
            "governor": {
                "multiplier": 0.5, "status": "REDUCED", "partial": True,
                "drawdown_multiplier": None, "trend_multiplier": 0.5,
                "unknown_axes": ["equity_drawdown"], "reasons": ["지수 추세 하회"],
            },
            "governor_sell_down_pending": "보유 축소는 미구현이다",
            "skipped": [{"symbol": "000660", "action": "BUY", "reason": "no_live_mark",
                         "reason_text": "라이브 관측가가 없다", "notional_krw": 1000.0}],
            "journal_errors": [],
            "fill_count": 0, "tranche_days": 12,
            "recorded_at_utc": "2026-08-04T02:00:00+00:00",
        })

        rebalance = self._body(dirs, snapshot_path, curve_path)["core"]["rebalance"]

        assert rebalance["available"] is True
        assert rebalance["governor"]["multiplier"] == 0.5
        assert rebalance["governor"]["unknown_axes"] == ["equity_drawdown"]
        assert rebalance["skipped"][0]["reason"] == "no_live_mark"
        assert rebalance["governor_sell_down_pending"]

    def test_corrupt_core_snapshot_is_not_downgraded_to_no_holdings(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        (self._partition(dirs) / "core_book.json").write_text("{corrupt", encoding="utf-8")

        core = self._body(dirs, snapshot_path, curve_path)["core"]

        assert core["status"] == "UNREADABLE"
        assert core["error"] and "손상" in core["error"]

    def test_corrupt_core_journal_is_unreadable_not_missing(self, dirs, snapshot_path, curve_path):
        """저널 crash-tail 은 **UNREADABLE** 이다 — "체결 없음"(MISSING)으로 내리면 화면이 "아직 안
        샀다"고 말하는데 실제로는 원장을 못 읽은 것이다(조용한 강등 금지)."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_core_fill(dirs)
        path = self._partition(dirs) / "core_fills.jsonl"
        path.write_text(path.read_text(encoding="utf-8") + '{"schema": "core_f', encoding="utf-8")

        core = self._body(dirs, snapshot_path, curve_path)["core"]

        assert core["status"] == "UNREADABLE"
        assert core["error"] and "판독 불가" in core["error"]

    def test_reverse_journal_mismatch_is_surfaced_as_loss_suspicion(
        self, dirs, snapshot_path, curve_path,
    ):
        """스냅샷 기록 수 > 저널 = 저널 유실 의심. 집행이 멈춰 있으므로 화면도 그 사실을 말해야 한다."""
        from stockbot.shared.contracts.core_book import (
            load_core_fills,
            rebuild_core_book_from_fills,
            save_core_book,
        )

        _state_dir, log_dir = dirs
        write_json(curve_path, _equity_ledger_doc())
        self._write_core_fill(dirs)
        save_core_book(
            rebuild_core_book_from_fills(
                load_core_fills(mode="counterfactual", ledger_dir=log_dir).fills,
                mode="counterfactual",
            ),
            ledger_dir=log_dir,
        )
        (self._partition(dirs) / "core_fills.jsonl").write_text("", encoding="utf-8")

        core = self._body(dirs, snapshot_path, curve_path)["core"]

        assert core["status"] == "UNREADABLE"
        assert "저널 유실 의심" in (core["error"] or "")

    def test_bucket_weights_flag_a_satellite_overrun(self, dirs, snapshot_path, curve_path):
        """실보유 버킷 비중 표시 + satellite 가 계약 상한(50%)을 넘으면 경고 플래그."""
        doc = _equity_ledger_doc()
        latest = doc["days"]["2026-08-03"]
        latest["open_positions_value_krw"] = latest["equity_krw"] * 0.7   # 전부 단타
        latest["core_read_status"] = "PRESENT"
        write_json(curve_path, doc)

        buckets = self._body(dirs, snapshot_path, curve_path)["buckets"]

        assert buckets["available"] is True
        assert buckets["core_pct"] == 0.0
        assert buckets["satellite_pct"] > buckets["satellite_cap_pct"]
        assert buckets["satellite_over_cap"] is True
        assert buckets["cash_pct"] == pytest.approx(30.0, abs=0.01)

    def test_ledger_row_ladder_carries_core_without_recomputing(
        self, dirs, snapshot_path, curve_path,
    ):
        """사다리 ①(자본곡선 행 분해)에는 core 가 **이미 합류**해 있다 — 화면이 다시 더하지 않는다."""
        doc = _equity_ledger_doc()
        latest = doc["days"]["2026-08-03"]
        latest["position_weights"] = [["005930", 1_100_000.0, 0.11]]
        latest["core_positions_value_krw"] = 100_000.0
        latest["core_cost_basis_krw"] = 100_000.0
        latest["core_position_count"] = 1
        latest["core_read_status"] = "PRESENT"
        write_json(curve_path, doc)
        self._write_core_fill(dirs, symbol="005930", qty=10, price=10_000.0)

        body = self._body(dirs, snapshot_path, curve_path)

        assert body["drift"]["holdings_source"] == "EQUITY_LEDGER_ROW"
        assert body["nav"]["core_position_count"] == 1
        assert body["nav"]["core_positions_value_krw"] == 100_000.0
        # 집중도 분자 = 원장 분해 그대로(1,100,000) — core 를 한 번 더 더하지 않는다.
        rows = body["concentration"]["rows"]
        assert [r["market_value_krw"] for r in rows] == [1_100_000.0]

    def test_nav_identity_holds_with_core_realized(self, dirs, snapshot_path, curve_path):
        """항등식에 core 실현이 포함된다 — 빠지면 트림이 난 날 원장이 자기모순으로 보인다."""
        doc = _equity_ledger_doc()
        latest = doc["days"]["2026-08-03"]
        latest["core_realized_net_krw"] = 50_000.0
        latest["equity_krw"] = latest["equity_krw"] + 50_000.0
        latest["core_read_status"] = "PRESENT"
        write_json(curve_path, doc)

        nav = self._body(dirs, snapshot_path, curve_path)["nav"]

        assert nav["core_realized_net_krw"] == 50_000.0
        assert nav["identity_ok"] is True


class TestPortfolioReviewAndSeedAdvice:
    """KP-5c/5d: "편입 근거 대비 현재" 리뷰 카드 + 시드 충전 조언.

    이 카드가 잠그는 계약 4가지: ①한 행이 편입 근거·계획·현재 성과·선별 맥락·계획 익절 계보를
    한 자리에서 답한다 ②결손은 전부 사유다(마크 없는 수익률·스크린 이탈·기한 없음) ③수익률·순위는
    **표시**이고 집행 입력이 아니다(리뷰 경로는 아무것도 쓰지 않는다) ④시드 조언은 드리프트 표가
    이미 낸 언더웨이트와 기존 현금 산식만 쓴다(부족분을 새 산식으로 재정의하지 않는다).
    """

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=self._observe(curve_path),
        ))

    def _observe(self, curve_path) -> Path:
        return Path(curve_path).parents[2] / "observe"

    def _body(self, dirs, snapshot_path, curve_path):
        return self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

    def _partition(self, dirs) -> Path:
        _state_dir, log_dir = dirs
        part = Path(log_dir) / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        return part

    # ------------------------------------------------------------------ 픽스처 writer
    def _target(
        self,
        symbol: str,
        *,
        weight: float = 0.04,
        added_date: str = "2026-08-03",
        thesis: bool = True,
        target_price: float = 92_000.0,
        horizon: int | None = 90,
        revision: str = "rev-2026-08-03T01:00:00Z",
    ):
        from stockbot.shared.contracts.portfolio_ledger import (
            DEFAULT_EXIT_ACTION,
            ExitThesis,
            PortfolioAdmission,
            PortfolioTarget,
        )

        return PortfolioTarget(
            symbol=symbol, sleeve="CORE", target_weight_frac=weight,
            admission=PortfolioAdmission(
                source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
                analysis_revision=revision,
            ),
            added_date=added_date, reason_codes=("core_accumulation",),
            exit_thesis=(
                ExitThesis(
                    target_price_krw=target_price, target_action=DEFAULT_EXIT_ACTION,
                    thesis_note="HBM 증설 사이클", invalidation_note="HBM 수주 취소",
                    review_horizon_days=horizon,
                ) if thesis else None
            ),
        )

    def _write_targets(self, dirs, *targets, revision: int = 4) -> None:
        from stockbot.shared.contracts.portfolio_ledger import PortfolioTargetSet

        write_json(
            self._partition(dirs) / "portfolio_targets.json",
            PortfolioTargetSet(
                revision=revision, asof_utc="2026-08-05T02:00:00+00:00",
                mode="counterfactual", targets=tuple(targets),
            ).to_dict(),
        )

    def _write_marks(self, dirs, prices: dict[str, float]) -> None:
        from stockbot.shared.paths import marks_path

        state_dir, _log_dir = dirs
        at = datetime.now(UTC).isoformat()
        write_json(marks_path(state_dir), {
            "version": 1,
            "marks": {symbol: {"price": price, "at": at} for symbol, price in prices.items()},
        })

    def _write_core_fill(
        self, dirs, *, symbol: str, qty: int, price: float, side=None,
        reason: str = "underweight_accumulate_to_target", trade_date: str = "2026-08-04",
        seq: int = 0,
    ) -> None:
        from stockbot.shared.contracts.core_book import (
            SIDE_BUY,
            CoreFill,
            append_core_fill,
            leg_cost_krw,
        )

        _state_dir, log_dir = dirs
        side = side or SIDE_BUY
        append_core_fill(
            CoreFill(
                symbol=symbol, side=side, qty=qty, price_krw=price,
                cost_krw=leg_cost_krw(side, qty * price),
                asof_utc=f"{trade_date}T05:00:00+00:00", trade_date=trade_date,
                reason=reason, mode="counterfactual",
                fill_id=f"{trade_date}-{symbol}-{seq}",
            ),
            ledger_dir=log_dir,
        )

    def _write_screen(
        self, curve_path, *, trading_date: str, ranked: tuple[str, ...], excluded: tuple[str, ...] = (),
    ):
        """실 producer(``build_core_screen``)로 만든 스크린 스냅샷 — 손으로 짠 dict 가 아니다.

        ``ranked`` 는 앞에 올수록 점수가 높게 들어가고, ``excluded`` 는 축 값이 하나도 없어 producer 가
        스스로 랭킹에서 빼는(사유 동반) 종목이다.
        """
        from stockbot.shared.contracts.core_screen import save_core_screen_snapshot
        from stockbot.strategies.ranking.core_screen import (
            CoreScreenParams,
            ScreenInput,
            build_core_screen,
        )

        inputs = [
            ScreenInput(
                symbol=symbol, name=f"종목{symbol}", board="KOSPI", sector="반도체",
                sector_code="1011", market_cap_100m=10_000 - i,
                earnings_yield=0.10 - 0.01 * i, sales_yield=1.0 - 0.1 * i,
                book_to_price=1.0 - 0.1 * i, roe_pct=20.0 - i,
                operating_yield=0.10 - 0.01 * i, momentum_12_7=0.20 - 0.01 * i,
                median_turnover_krw=5e8, close=10_000.0, close_date=trading_date.replace("-", ""),
            )
            for i, symbol in enumerate(ranked)
        ]
        inputs += [
            ScreenInput(
                symbol=symbol, name=f"종목{symbol}", board="KOSPI", sector="반도체",
                sector_code="1011", median_turnover_krw=5e8, close=10_000.0,
                close_date=trading_date.replace("-", ""),
                blank_reasons=("fundamentals_missing",),
            )
            for symbol in excluded
        ]
        snapshot = build_core_screen(
            inputs, market="KR", trading_date=trading_date,
            generated_at_utc=f"{trading_date}T08:00:00+00:00",
            price_asof=trading_date.replace("-", ""),
            momentum_window=("20250721", "20251223"),
            value_asof=trading_date.replace("-", ""),
            sector_asof=trading_date.replace("-", ""),
            # 표본 하한을 낮춘다 — 실운영은 2,400여 종목이라 기본값(30)이 맞지만 픽스처를 그 크기로
            # 만들면 테스트가 producer 성능 시험이 된다(등수 계약은 표본 수와 무관하다).
            params=CoreScreenParams(top_n=5, min_sector_group=2, min_market_obs=2),
        )
        save_core_screen_snapshot(snapshot, observe_dir=self._observe(curve_path))
        return snapshot

    # ------------------------------------------------------------------ 결손 정직
    def test_no_targets_says_review_after_admission_not_an_empty_card(
        self, dirs, snapshot_path, curve_path,
    ):
        """편입 전이면 리뷰도 시드 조언도 **사유**를 말한다(빈 카드·0원 금지)."""
        write_json(curve_path, _equity_ledger_doc())

        body = self._body(dirs, snapshot_path, curve_path)

        review, seed = body["review"], body["seed_advice"]
        assert review["status"] == "MISSING" and review["rows"] == []
        assert "편입" in review["blank_reason"]
        assert seed["status"] == "MISSING" and seed["shortfall_krw"] is None
        assert "편입 후 산출" in seed["blank_reason"]

    def test_a_corrupt_target_ledger_never_becomes_an_empty_review(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        (self._partition(dirs) / "portfolio_targets.json").write_text("{corrupt", encoding="utf-8")

        body = self._body(dirs, snapshot_path, curve_path)

        assert body["review"]["status"] == "UNREADABLE" and body["review"]["error"]
        assert body["seed_advice"]["status"] == "UNREADABLE"
        assert body["seed_advice"]["shortfall_krw"] is None

    def test_missing_screen_snapshot_is_a_reason_not_a_fake_rank(
        self, dirs, snapshot_path, curve_path,
    ):
        """스크린을 한 번도 안 돌렸으면 순위를 지어내지 않는다 — 무엇을 돌려야 하는지 말한다."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))

        review = self._body(dirs, snapshot_path, curve_path)["review"]

        assert review["screen"]["status"] == "UNAVAILABLE"
        assert "run_core_screen" in review["screen"]["blank_reason"]
        cell = review["rows"][0]["screen"]
        assert cell["status"] == "UNAVAILABLE" and cell["rank"] is None and cell["blank_reason"]

    # ------------------------------------------------------------------ 리뷰 행 전 요소
    def test_a_review_row_answers_admission_plan_performance_and_screen_context(
        self, dirs, snapshot_path, curve_path,
    ):
        """한 행 = 편입 시점 + 논지·목표 + 현재 성과 + 선별 맥락 + 계획 익절 계보."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930", added_date="2026-08-03"))
        self._write_core_fill(dirs, symbol="005930", qty=10, price=80_000.0)
        self._write_marks(dirs, {"005930": 88_000.0})
        self._write_screen(curve_path, trading_date="2026-08-03", ranked=("005930", "000660"))
        self._write_screen(curve_path, trading_date="2026-08-04", ranked=("000660", "005930"))

        review = self._body(dirs, snapshot_path, curve_path)["review"]
        row = review["rows"][0]

        assert review["status"] == "PRESENT" and row["symbol"] == "005930"
        # ① 편입 시점·근거
        assert row["added_date"] == "2026-08-03" and row["held_days"] >= 0
        assert row["admission"]["analysis_revision"] == "rev-2026-08-03T01:00:00Z"
        assert row["reason_labels"] == ["코어 장기 모아가기"]
        # ② 계획
        assert row["exit_thesis"]["target_price_krw"] == 92_000.0
        assert row["exit_thesis"]["distance_to_target_pct"] == pytest.approx(4.5454, abs=1e-3)
        # ③ 현재(core 보유 평가 + 취득 대비 수익률 — 평단 80,000 → 마크 88,000 = +10%)
        pos = row["position"]
        assert pos["held"] is True and pos["marked"] is True and pos["quantity"] == 10
        assert pos["price_basis"] == "MARK"
        assert pos["return_pct"] == pytest.approx(10.0, abs=0.2)
        assert pos["return_blank_reason"] is None
        # ④ 선별 맥락: 편입일 1위 → 최신 2위(하락)
        screen = row["screen"]
        assert screen["status"] == "RANKED" and screen["rank"] == 2 and screen["total"] == 2
        assert screen["admitted_rank"] == 1 and screen["admitted_trading_date"] == "2026-08-03"
        assert screen["rank_delta"] == -1 and screen["direction"] == "DOWN"
        assert screen["same_snapshot"] is False
        # ⑤ 계획 익절 계보는 아직 없다(매수만 있었다)
        assert row["thesis_fills"] == [] and row["thesis_fill_count"] == 0
        # 표시/집행 경계 문구는 payload 가 소유한다(화면 하드코딩 금지)
        assert "기계 매도는 계획" in review["display_only_note"]

    def test_a_holding_without_a_fresh_mark_states_the_reason_instead_of_zero_percent(
        self, dirs, snapshot_path, curve_path,
    ):
        """마크가 없으면 취득가 평가라 수익률이 구조적으로 0% 다 — 값 대신 사유를 낸다."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))
        self._write_core_fill(dirs, symbol="005930", qty=10, price=80_000.0)

        row = self._body(dirs, snapshot_path, curve_path)["review"]["rows"][0]

        pos = row["position"]
        assert pos["held"] is True and pos["marked"] is False
        assert pos["price_basis"] == "COST" and pos["return_pct"] is None
        assert "0%" in pos["return_blank_reason"]

    def test_a_target_with_no_core_holding_says_why_it_is_zero_shares(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))

        pos = self._body(dirs, snapshot_path, curve_path)["review"]["rows"][0]["position"]

        assert pos["held"] is False and pos["return_pct"] is None
        assert "적립" in pos["blank_reason"] and "계획 익절" in pos["blank_reason"]

    def test_a_broken_core_ledger_is_unknown_holding_not_zero_shares(
        self, dirs, snapshot_path, curve_path,
    ):
        """core 원장 손상은 "안 샀다"가 아니다 — 보유 미상(held=None)으로 말한다(§D 강등 금지)."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))
        (self._partition(dirs) / "core_fills.jsonl").write_text("{broken\n", encoding="utf-8")

        review = self._body(dirs, snapshot_path, curve_path)["review"]
        pos = review["rows"][0]["position"]

        assert pos["held"] is None and pos["quantity"] is None
        assert "0주가 아니라" in pos["blank_reason"]
        assert review["core_blank_reason"]

    def test_an_overdue_review_horizon_is_flagged_with_elapsed_days(
        self, dirs, snapshot_path, curve_path,
    ):
        """재평가 기한 경과는 **며칠 지났는지**까지 말한다(§KP ④ 재구성 분기의 알람)."""
        write_json(curve_path, _equity_ledger_doc())
        added = (datetime.now(UTC).date() - timedelta(days=100)).isoformat()
        self._write_targets(dirs, self._target("005930", added_date=added, horizon=90))

        review = self._body(dirs, snapshot_path, curve_path)["review"]
        due = review["rows"][0]["review_due"]

        assert due["status"] == "OVERDUE" and due["overdue_days"] >= 9
        assert "재평가 기한 경과" in due["note"]
        assert review["overdue_count"] == 1

    def test_a_plan_without_a_horizon_is_unknown_not_on_time(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930", horizon=None))

        due = self._body(dirs, snapshot_path, curve_path)["review"]["rows"][0]["review_due"]

        assert due["status"] == "UNKNOWN" and due["due_date"] is None
        assert due["overdue_days"] is None and due["days_remaining"] is None

    def test_a_symbol_dropped_from_the_screen_is_shown_with_its_exclusion_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        """스크린 이탈은 기회비용 축의 신호다 — 왜 빠졌는지까지 말해야 순위 하락과 구분된다."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))
        self._write_screen(
            curve_path, trading_date="2026-08-04", ranked=("000660", "035720"),
            excluded=("005930",),
        )

        review = self._body(dirs, snapshot_path, curve_path)["review"]
        cell = review["rows"][0]["screen"]

        assert cell["status"] == "DROPPED" and cell["rank"] is None
        assert cell["exclusion_reasons"] and "스크린 이탈" in cell["blank_reason"]
        assert review["dropped_count"] == 1

    def test_a_missing_admission_day_snapshot_blocks_comparison_with_a_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930", added_date="2026-07-01"))
        self._write_screen(curve_path, trading_date="2026-08-04", ranked=("005930", "000660"))

        cell = self._body(dirs, snapshot_path, curve_path)["review"]["rows"][0]["screen"]

        assert cell["status"] == "RANKED" and cell["rank"] == 1
        assert cell["admitted_rank"] is None and cell["rank_delta"] is None
        assert "2026-07-01" in cell["admitted_blank_reason"]

    def test_the_same_snapshot_is_not_dressed_up_as_a_rank_move(
        self, dirs, snapshot_path, curve_path,
    ):
        """편입 당일이면 비교 대상이 자기 자신이다 — 화살표를 만들지 않는다."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930", added_date="2026-08-04"))
        self._write_screen(curve_path, trading_date="2026-08-04", ranked=("005930", "000660"))

        cell = self._body(dirs, snapshot_path, curve_path)["review"]["rows"][0]["screen"]

        assert cell["same_snapshot"] is True
        assert cell["rank"] == cell["admitted_rank"] == 1 and cell["rank_delta"] == 0

    def test_plan_exit_fills_are_traced_per_symbol(self, dirs, snapshot_path, curve_path):
        """계획 익절 계보 = core 저널의 ``thesis_target_reached`` 매도만(적립 트림과 다른 축)."""
        from stockbot.shared.contracts.core_book import SIDE_SELL

        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))
        self._write_core_fill(dirs, symbol="005930", qty=10, price=80_000.0)
        self._write_core_fill(
            dirs, symbol="005930", qty=5, price=92_000.0, side=SIDE_SELL,
            reason="thesis_target_reached", trade_date="2026-08-05",
        )

        review = self._body(dirs, snapshot_path, curve_path)["review"]
        row = review["rows"][0]

        assert row["thesis_fill_count"] == 1 and len(row["thesis_fills"]) == 1
        assert row["thesis_fills"][0]["qty"] == 5
        assert row["thesis_fills"][0]["reason"] == "thesis_target_reached"
        assert review["thesis_fill_count"] == 1

    def test_the_review_card_writes_nothing(self, dirs, snapshot_path, curve_path):
        """리뷰·시드 조언은 읽기 전용이다 — 원장·스크린 바이트가 그대로여야 한다."""
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930"))
        self._write_core_fill(dirs, symbol="005930", qty=10, price=80_000.0)
        self._write_screen(curve_path, trading_date="2026-08-04", ranked=("005930", "000660"))
        part = self._partition(dirs)
        watched = [
            curve_path, part / "portfolio_targets.json", part / "core_fills.jsonl",
            self._observe(curve_path) / "core_screen" / "KR_2026-08-04.json",
        ]
        before = {path: path.read_bytes() for path in watched}

        body = self._body(dirs, snapshot_path, curve_path)

        assert body["review"]["status"] == "PRESENT"
        assert {path: path.read_bytes() for path in watched} == before

    # ------------------------------------------------------------------ KP-5d 시드 충전 조언
    def test_seed_advice_recommends_a_top_up_when_cash_cannot_fill_the_targets(
        self, dirs, snapshot_path, curve_path,
    ):
        """부족분 = 언더웨이트 총액 - 현금. 자본 1,000만 · 목표 밖 보유 950만 → 현금 50만뿐."""
        doc = _equity_ledger_doc()
        latest = doc["days"]["2026-08-03"]
        # 목표 없는 종목이 자본을 거의 다 물고 있는 상태(현금 = 자본 - 보유 = 50만).
        latest["position_weights"] = [["035720", 9_500_000.0, 0.95]]
        latest["open_positions_value_krw"] = 9_500_000.0
        latest["cost_basis_krw"] = 9_400_000.0
        write_json(curve_path, doc)
        self._write_targets(
            dirs,
            self._target("005930", weight=0.10),
            self._target("000660", weight=0.10),
        )

        body = self._body(dirs, snapshot_path, curve_path)
        seed, drift = body["seed_advice"], body["drift"]

        # 목표 20% = 200만(둘 다 미보유) · 현금 = 1,000만 - 950만 = 50만 → 부족분 150만
        assert seed["status"] == "PRESENT" and drift["equity_krw"] == 10_000_000.0
        assert seed["underweight_total_krw"] == pytest.approx(2_000_000.0, abs=1.0)
        assert seed["underweight_symbol_count"] == 2
        assert seed["cash_krw"] == pytest.approx(500_000.0, abs=1.0)
        assert seed["shortfall_krw"] == pytest.approx(1_500_000.0, abs=1.0)
        assert seed["recommendation"] == "TOP_UP" and "시드 충전 권고" in seed["headline"]
        assert "다 채우려면" in seed["tranche_note"]

    def test_seed_advice_says_no_top_up_is_needed_when_cash_covers_the_gap(
        self, dirs, snapshot_path, curve_path,
    ):
        write_json(curve_path, _equity_ledger_doc())
        self._write_targets(dirs, self._target("005930", weight=0.04))

        seed = self._body(dirs, snapshot_path, curve_path)["seed_advice"]

        # 목표 4% = 40만 · 보유 0 · 현금 = 자본 - 보유평가 → 충분
        assert seed["recommendation"] == "SUFFICIENT" and seed["shortfall_krw"] == 0.0
        assert "충전이 필요하지 않습니다" in seed["headline"]

    def test_seed_advice_reuses_the_drift_rows_not_a_second_formula(
        self, dirs, snapshot_path, curve_path,
    ):
        """언더웨이트는 드리프트 표가 낸 행에서만 나온다 — 목표 없는 보유는 분모에 끼지 않는다."""
        write_json(curve_path, _equity_ledger_doc())
        write_json(
            self._partition(dirs) / "shadow_book.json",
            _book_doc(("035720", 50_000.0, 4, 60_000.0), realized=-100_000.0),
        )
        self._write_targets(dirs, self._target("005930", weight=0.10))

        body = self._body(dirs, snapshot_path, curve_path)
        seed = body["seed_advice"]
        rows = {r["symbol"]: r for r in body["drift"]["rows"]}

        assert rows["035720"]["status"] == "UNTARGETED"     # 목표 없는 보유
        # 목표 10% 하나만 언더웨이트로 센다(UNTARGETED 는 target_frac=0 이라 기여 0).
        # 분모는 드리프트가 쓴 **그 자본**이다 — 카드가 자기 자본을 다시 만들지 않는다.
        assert seed["underweight_symbol_count"] == 1
        assert seed["equity_krw"] == body["drift"]["equity_krw"]
        assert seed["underweight_total_krw"] == pytest.approx(
            0.10 * body["drift"]["equity_krw"], abs=1.0
        )

    # ------------------------------------------------------------------ 영수증 thesis_fills 배선
    def test_the_receipt_plan_exit_fills_reach_the_screen(
        self, dirs, snapshot_path, curve_path,
    ):
        """KP-5b 영수증이 쓰는 ``thesis_fills`` 를 화면이 읽는다(생산자만 있고 소비자 0 금지)."""
        write_json(curve_path, _equity_ledger_doc())
        write_json(self._partition(dirs) / "core_rebalance_status.json", {
            "schema": "core_rebalance_status.v1", "status": "EXECUTED",
            "trade_date": "2026-08-05", "fills": [], "fill_count": 2,
            "thesis_fills": [{
                "symbol": "005930", "side": "SELL", "qty": 5, "price_krw": 92_000.0,
                "cost_krw": 1_000.0, "trade_date": "2026-08-05",
                "reason": "thesis_target_reached", "target_frac": 0.04, "proposed_frac": 0.02,
                "note": "thesis 도달 익절(절반 축소)",
            }],
            "thesis_fill_count": 1,
            "skipped": [], "journal_errors": [], "recorded_at_utc": "2026-08-05T05:00:00+00:00",
        })

        rebalance = self._body(dirs, snapshot_path, curve_path)["core"]["rebalance"]

        assert rebalance["available"] is True and rebalance["thesis_fill_count"] == 1
        assert rebalance["thesis_fills"][0]["symbol"] == "005930"
        assert rebalance["thesis_fills"][0]["qty"] == 5

    def test_an_old_receipt_without_plan_exit_fields_is_not_reported_as_zero(
        self, dirs, snapshot_path, curve_path,
    ):
        """KP-5b 이전 영수증에는 그 필드가 없다 — 없음(None)과 0건을 구분한다."""
        write_json(curve_path, _equity_ledger_doc())
        write_json(self._partition(dirs) / "core_rebalance_status.json", {
            "schema": "core_rebalance_status.v1", "status": "NO_ACTION",
            "trade_date": "2026-08-04", "fills": [], "fill_count": 0,
            "skipped": [], "journal_errors": [], "recorded_at_utc": "2026-08-04T05:00:00+00:00",
        })

        rebalance = self._body(dirs, snapshot_path, curve_path)["core"]["rebalance"]

        assert rebalance["thesis_fills"] == [] and rebalance["thesis_fill_count"] is None


class TestPortfolioSleevePlanGap:
    """DK-18 S7 A4/D3: 국면 플랜 슬리브 **목표** vs 실보유 갭 + 구축 계획 브리핑 문장.

    이 카드가 잠그는 계약 5가지: ①4행(DAY/SWING/CORE/CASH) 갭이 **플랜 파일 값 그대로** 나온다
    (화면 재계산 0) ②슬리브를 모르는 보유는 **어느 행에도 합산되지 않고** 금액과 사유로 격리된다
    ③플랜 결손 3종(MISSING/UNREADABLE/DEGRADED)은 빈 표가 아니라 **사유와 함께** 빈다 ④충전 배분은
    슬리브 갭에서만 나오고 합이 1이며 월 적립 금액은 **만들지 않는다**(입출금 축 부재) ⑤문장의 모든
    숫자는 인용한 fact 에서 나온다(자기검증이 깨지면 문장을 폐기한다).
    """

    @pytest.fixture
    def curve_path(self, tmp_path):
        return tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    def _learning(self, curve_path) -> Path:
        return Path(curve_path).parents[1]

    def _client(self, dirs, snapshot_path, curve_path):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir,
            surface_snapshot_path=snapshot_path, equity_curve_path=curve_path,
            observe_dir=Path(curve_path).parents[2] / "observe",
            # 플랜 계층 루트도 같은 tmp 로 준다 — 프로덕션에서 두 경로가 같은 ``resolve_learning_dir``
            # 로 풀리므로(stockbot/surface/dashboard/app.py), 여기서도 ``/api/portfolio`` 와 ``/api/regime_plan`` 이
            # **같은 디렉토리**를 읽는지 함께 확인한다.
            learning_dir=self._learning(curve_path),
        ))

    def _body(self, dirs, snapshot_path, curve_path):
        return self._client(dirs, snapshot_path, curve_path).get("/api/portfolio").json()

    # ------------------------------------------------------------------ 픽스처 writer
    def _write_plan(self, curve_path, *, trend: str | None = "bull", vol: str | None = "normal"):
        """실 producer(``build_regime_plan``)로 만든 플랜 파일 — 손으로 짠 dict 가 아니다.

        ``trend=None`` 이면 producer 스스로 ``DEGRADED_REGIME_UNKNOWN`` + ``degrade_note`` 를 낸다
        (화면이 그 사유를 그대로 보존하는지 확인하는 입력).
        """
        from stockbot.portfolio.regime_plan import build_regime_plan

        plan = build_regime_plan(
            market_context={
                "kospi": {"trend_state": trend, "volatility_state": vol},
                "asof_session": "2026-08-03",
                "source": {"kind": "SCAN_PROVENANCE"},
            },
            candidate_doc=None, core_doc=None, upcoming_events=None,
            trading_date="2026-08-03", now_utc_iso="2026-08-03T04:00:00+00:00",
        )
        plan_dir = self._learning(curve_path) / "regime_plan"
        plan_dir.mkdir(parents=True, exist_ok=True)
        write_json(plan_dir / "regime_plan_2026-08-03.json", plan)
        return plan

    def _write_curve(self, curve_path, *, weights, open_value: float):
        doc = _equity_ledger_doc()
        latest = doc["days"]["2026-08-03"]
        latest["position_weights"] = weights
        latest["open_positions_value_krw"] = open_value
        latest["position_count"] = len(weights)
        write_json(curve_path, doc)

    def _row(self, symbol: str, *, qty: int, price: float, sleeve: str | None, source=...):
        """표면 보유행 1건. ``sleeve=None`` 이면 **키 자체를 넣지 않는다**(A3 착지 전 스냅샷)."""
        row = _position_row(symbol, qty=qty, entry=price, current=price)
        if sleeve is not None:
            row["sleeve"] = sleeve
            row["sleeve_source"] = "style_at_entry" if source is ... else source
        return row

    def _write_snapshot(self, snapshot_path, *rows):
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        write_json(snapshot_path, _surface_doc(positions={
            "rows": list(rows), "book_source": "shadow_book",
            "blank_reason": None, "error": None,
        }))

    def _held(self, dirs, snapshot_path, curve_path, *, day=True, swing=True):
        """단타 300만 + 스윙 100만 = satellite 400만 · 자본 1,000만 · 현금 600만."""
        self._write_curve(
            curve_path,
            weights=[["005930", 3_000_000.0, 0.3], ["000660", 1_000_000.0, 0.1]],
            open_value=4_000_000.0,
        )
        self._write_snapshot(
            snapshot_path,
            self._row("005930", qty=30, price=100_000.0, sleeve="DAY" if day else None),
            self._row("000660", qty=10, price=100_000.0, sleeve="SWING" if swing else None),
        )

    # ------------------------------------------------------------------ ① 4행 갭
    def test_four_sleeve_rows_come_from_the_plan_file_verbatim(
        self, dirs, snapshot_path, curve_path,
    ):
        plan = self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        body = self._body(dirs, snapshot_path, curve_path)
        sleeve_plan = body["sleeve_plan"]
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}

        assert sleeve_plan["plan_status"] == "OK"
        assert [row["sleeve"] for row in sleeve_plan["rows"]] == ["DAY", "SWING", "CORE", "CASH"]
        by_sleeve = plan["targets"]["by_sleeve"]
        # 목표는 플랜 값 **그대로**(화면이 다시 나누지 않는다).
        for sleeve in ("DAY", "SWING", "CORE", "CASH"):
            assert rows[sleeve]["target_pct"] == by_sleeve[sleeve]["pct"]
        # 실보유 = 자본 버킷이 낸 값(단타 300만/1,000만 = 30% · 스윙 10% · 코어 0% · 현금 60%).
        assert rows["DAY"]["actual_pct"] == pytest.approx(30.0, abs=0.01)
        assert rows["SWING"]["actual_pct"] == pytest.approx(10.0, abs=0.01)
        assert rows["CORE"]["actual_pct"] == pytest.approx(0.0, abs=0.01)
        assert rows["CASH"]["actual_pct"] == pytest.approx(60.0, abs=0.01)
        # 갭 = 목표 - 실보유(비중·금액 둘 다) · 방향은 부호로만(밴드를 지어내지 않는다).
        assert rows["SWING"]["gap_pp"] == pytest.approx(
            by_sleeve["SWING"]["pct"] - 10.0, abs=0.01
        )
        assert rows["SWING"]["gap_krw"] == pytest.approx(
            rows["SWING"]["gap_pp"] / 100.0 * 10_000_000.0, abs=1.0
        )
        assert rows["SWING"]["gap_direction"] == "UNDER"
        assert rows["DAY"]["gap_direction"] == "OVER"      # 목표 23.33% < 실보유 30%
        assert sleeve_plan["split_source"]["split_basis"] == "UNMEASURED_PRIOR"
        assert sleeve_plan["split_source"]["owner_decision_pending"] is True
        assert sleeve_plan["build_phase"] == "HELD"

    def test_the_gap_table_uses_the_bucket_denominator_not_a_second_equity(
        self, dirs, snapshot_path, curve_path,
    ):
        """분모는 자본 버킷이 이미 해소한 자본 하나다 — 같은 화면에 두 자본이 생기면 갭이 갈린다."""
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        body = self._body(dirs, snapshot_path, curve_path)
        buckets, sleeve_plan = body["buckets"], body["sleeve_plan"]
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}

        assert sleeve_plan["equity_krw"] == buckets["equity_krw"] == 10_000_000.0
        assert rows["CORE"]["actual_pct"] == buckets["core_pct"]
        assert rows["CASH"]["actual_pct"] == buckets["cash_pct"]
        # satellite 총액은 원장이 소유하고 표면 행은 **비율만** 준다(합이 어긋나면 그대로 표기).
        assert sleeve_plan["actual_basis"]["satellite_value_krw"] == 4_000_000.0
        assert sleeve_plan["actual_basis"]["rows_total_krw"] == 4_000_000.0
        assert sleeve_plan["actual_basis"]["mix_divergence_pct"] == pytest.approx(0.0, abs=0.01)
        assert sleeve_plan["actual_basis"]["mix_basis"] == "SURFACE_POSITION_ROWS"

    def test_a_stale_surface_is_scaled_to_the_ledger_total_and_the_gap_is_reported(
        self, dirs, snapshot_path, curve_path,
    ):
        """표면이 원장보다 크면(다른 시각) 비율만 쓰고 총액은 원장을 따른다 — 어긋남은 표기한다."""
        self._write_plan(curve_path)
        self._write_curve(
            curve_path,
            weights=[["005930", 3_000_000.0, 0.3], ["000660", 1_000_000.0, 0.1]],
            open_value=4_000_000.0,
        )
        # 표면 합 500만(단타 400만 · 스윙 100만) vs 원장 satellite 400만 → 비율 4:1, 총액 400만.
        self._write_snapshot(
            snapshot_path,
            self._row("005930", qty=40, price=100_000.0, sleeve="DAY"),
            self._row("000660", qty=10, price=100_000.0, sleeve="SWING"),
        )

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}

        assert rows["DAY"]["actual_value_krw"] == pytest.approx(3_200_000.0, abs=1.0)
        assert rows["SWING"]["actual_value_krw"] == pytest.approx(800_000.0, abs=1.0)
        assert sleeve_plan["actual_basis"]["rows_total_krw"] == 5_000_000.0
        assert sleeve_plan["actual_basis"]["mix_divergence_pct"] == pytest.approx(25.0, abs=0.01)

    # ------------------------------------------------------------------ ② 미상 격리
    def test_positions_without_the_a3_sleeve_key_are_isolated_not_folded_into_day(
        self, dirs, snapshot_path, curve_path,
    ):
        """A3 착지 전 스냅샷(sleeve 키 부재) = 전액 미상. DAY 로 접으면 관리 해석이 통째로 틀어진다."""
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path, day=False, swing=False)

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}
        unknown = sleeve_plan["unknown_sleeve"]

        assert rows["DAY"]["actual_value_krw"] == 0.0 and rows["SWING"]["actual_value_krw"] == 0.0
        assert unknown["value_krw"] == 4_000_000.0
        assert unknown["actual_pct"] == pytest.approx(40.0, abs=0.01)
        assert unknown["position_count"] == 2
        assert unknown["reasons"] == {"SLEEVE_FIELD_ABSENT": 2}
        # 미상은 어느 슬리브 행에도 더해지지 않는다(4행 실보유 합 + 미상 = 100%).
        total = sum(
            rows[sleeve]["actual_pct"] for sleeve in ("DAY", "SWING", "CORE", "CASH")
        ) + unknown["actual_pct"]
        assert total == pytest.approx(100.0, abs=0.01)

    def test_an_unknown_style_at_entry_is_reported_with_its_own_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        """A3 착지 후에도 원장에 style 이 없으면 sleeve=UNKNOWN/source=MISSING 이 온다."""
        self._write_plan(curve_path)
        self._write_curve(
            curve_path, weights=[["005930", 3_000_000.0, 0.3]], open_value=3_000_000.0,
        )
        self._write_snapshot(
            snapshot_path,
            self._row("005930", qty=30, price=100_000.0, sleeve="UNKNOWN", source="MISSING"),
        )

        unknown = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]["unknown_sleeve"]

        assert unknown["reasons"] == {"STYLE_AT_ENTRY_MISSING": 1}
        assert unknown["value_krw"] == 3_000_000.0

    def test_a_core_label_in_the_satellite_book_is_isolated_not_double_counted(
        self, dirs, snapshot_path, curve_path,
    ):
        """satellite 장부의 CORE 라벨을 CORE 행에 더하면 core 원장과 같은 돈을 두 번 센다."""
        self._write_plan(curve_path)
        self._write_curve(
            curve_path, weights=[["005930", 3_000_000.0, 0.3]], open_value=3_000_000.0,
        )
        self._write_snapshot(
            snapshot_path, self._row("005930", qty=30, price=100_000.0, sleeve="CORE"),
        )

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}

        assert rows["CORE"]["actual_value_krw"] == 0.0        # core 원장은 비어 있다
        assert sleeve_plan["unknown_sleeve"]["reasons"] == {"CORE_LABEL_IN_SATELLITE_BOOK": 1}
        assert sleeve_plan["unknown_sleeve"]["value_krw"] == 3_000_000.0

    def test_a_ledger_satellite_without_surface_rows_becomes_unknown_with_a_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        """원장은 보유를 아는데 표면이 비었다 — 지평을 모르므로 전액 미상(0 으로 접지 않는다)."""
        self._write_plan(curve_path)
        self._write_curve(
            curve_path, weights=[["005930", 3_000_000.0, 0.3]], open_value=3_000_000.0,
        )

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]

        assert sleeve_plan["unknown_sleeve"]["value_krw"] == 3_000_000.0
        assert sleeve_plan["unknown_sleeve"]["reasons"] == {"SURFACE_ROWS_ABSENT": 1}
        assert "표면 보유행이 0건" in sleeve_plan["actual_basis"]["note"]

    # ------------------------------------------------------------------ ③ 결손 3종
    def test_a_missing_plan_blanks_the_gap_table_with_a_reason(
        self, dirs, snapshot_path, curve_path,
    ):
        self._held(dirs, snapshot_path, curve_path)

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]

        assert sleeve_plan["plan_status"] == "MISSING"
        assert "desk-regime-plan" in sleeve_plan["blank_reason"]
        for row in sleeve_plan["rows"]:
            assert row["target_pct"] is None and row["gap_pp"] is None
            assert row["blank_reason"]
            # 실보유는 그대로 산다 — 목표가 없다고 현재를 지우지 않는다.
            assert row["actual_pct"] is not None

    def test_a_degraded_plan_keeps_the_hold_previous_plan_wording(
        self, dirs, snapshot_path, curve_path,
    ):
        plan = self._write_plan(curve_path, trend=None, vol=None)
        self._held(dirs, snapshot_path, curve_path)

        body = self._body(dirs, snapshot_path, curve_path)
        sleeve_plan = body["sleeve_plan"]

        assert plan["status"] == "DEGRADED_REGIME_UNKNOWN" and plan["targets"] is None
        assert sleeve_plan["plan_status"] == "DEGRADED"
        # 생산자가 쓴 문구를 **그대로** 보존한다(요약·재작성 금지).
        assert sleeve_plan["blank_reason"] == plan["regime"]["degrade_note"]
        assert "직전 플랜 유지 권고" in sleeve_plan["blank_reason"]
        assert all(row["target_pct"] is None for row in sleeve_plan["rows"])

    def test_a_corrupt_plan_file_is_unreadable_on_both_surfaces(
        self, dirs, snapshot_path, curve_path,
    ):
        """손상 파일은 두 표면에서 같은 UNREADABLE 이다 — 500 도, 빈 정상도 아니다."""
        self._held(dirs, snapshot_path, curve_path)
        plan_dir = self._learning(curve_path) / "regime_plan"
        plan_dir.mkdir(parents=True, exist_ok=True)
        (plan_dir / "regime_plan_2026-08-03.json").write_text("{not json", encoding="utf-8")

        client = self._client(dirs, snapshot_path, curve_path)
        plan_body = client.get("/api/regime_plan").json()
        sleeve_plan = client.get("/api/portfolio").json()["sleeve_plan"]

        assert plan_body["status"] == "UNREADABLE" and plan_body["plan"] is None
        assert sleeve_plan["plan_status"] == "UNREADABLE"
        assert "판독 불가" in sleeve_plan["blank_reason"]

    def test_a_plan_without_the_sleeve_split_says_so_instead_of_showing_zero_targets(
        self, dirs, snapshot_path, curve_path,
    ):
        """A2 이전 플랜(by_sleeve 부재)을 0% 목표로 강등하지 않는다."""
        self._held(dirs, snapshot_path, curve_path)
        plan_dir = self._learning(curve_path) / "regime_plan"
        plan_dir.mkdir(parents=True, exist_ok=True)
        write_json(plan_dir / "regime_plan_2026-08-03.json", {
            "schema_version": "regime_plan.v1", "status": "OK",
            "targets": {"attack_pct": 70, "core_pct": 25, "cash_pct": 5, "stance": "x"},
        })

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]

        assert sleeve_plan["plan_status"] == "DEGRADED"
        assert "by_sleeve" in sleeve_plan["blank_reason"]
        assert all(row["target_pct"] is None for row in sleeve_plan["rows"])

    # ------------------------------------------------------------------ ④ 시드 슬리브 축
    def test_seed_allocation_splits_one_won_by_sleeve_gap_and_sums_to_one(
        self, dirs, snapshot_path, curve_path,
    ):
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        seed = self._body(dirs, snapshot_path, curve_path)["seed_advice"]
        allocation = seed["allocation_ratio"]
        rows = {row["sleeve"]: row for row in seed["by_sleeve"]["rows"]}

        assert [row["sleeve"] for row in seed["by_sleeve"]["rows"]] == ["CORE", "SWING", "DAY"]
        assert [row["priority"] for row in seed["by_sleeve"]["rows"]] == [1, 2, 3]
        assert allocation["basis"] == "SLEEVE_GAP_KRW" and allocation["excluded"] == ["CASH"]
        assert sum(allocation["by_sleeve"].values()) == pytest.approx(1.0, abs=1e-9)
        assert allocation["total"] == pytest.approx(1.0, abs=1e-9)
        # 배분은 갭 금액에 비례한다(스윙 갭 > 코어 갭) · 과다인 단타는 0(부족하지 않다).
        assert allocation["by_sleeve"]["SWING"] > allocation["by_sleeve"]["CORE"] > 0.0
        assert rows["DAY"]["allocation_ratio"] == 0.0 and rows["DAY"]["needs_top_up"] is False
        assert "진입 게이트" in rows["DAY"]["fill_path"] and "진입 게이트" in rows["SWING"]["fill_path"]
        assert "적립 사다리" in rows["CORE"]["fill_path"]
        # 종목·수량을 배정하지 않는다(이 카드는 예산 축이다).
        assert not any(
            key in row for row in seed["by_sleeve"]["rows"] for key in ("symbol", "qty", "symbols")
        )

    def test_seed_sleeve_axis_is_blank_with_a_reason_when_the_plan_is_missing(
        self, dirs, snapshot_path, curve_path,
    ):
        self._held(dirs, snapshot_path, curve_path)

        seed = self._body(dirs, snapshot_path, curve_path)["seed_advice"]

        assert seed["by_sleeve"]["status"] == "UNAVAILABLE"
        assert "desk-regime-plan" in seed["by_sleeve"]["blank_reason"]
        assert seed["allocation_ratio"]["by_sleeve"] == {}
        assert seed["allocation_ratio"]["total"] is None
        assert all(row["allocation_ratio"] is None for row in seed["by_sleeve"]["rows"])
        # 종목 목표 축(기존 산식)은 그대로 살아 있다 — 슬리브 축 결손이 카드를 지우지 않는다.
        assert seed["status"] in ("PRESENT", "MISSING", "UNREADABLE", "UNAVAILABLE")

    @pytest.mark.parametrize("with_plan", [True, False])
    def test_the_monthly_deposit_axis_is_always_unsupported(
        self, dirs, snapshot_path, curve_path, with_plan,
    ):
        """섀도우 원장에 입출금 사건이 없으므로 월 적립액은 **만들지 않는다**(0 원 위장 금지)."""
        if with_plan:
            self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        deposit = self._body(dirs, snapshot_path, curve_path)["seed_advice"]["deposit_axis"]

        assert deposit["health"] == "UNSUPPORTED"
        assert deposit["missing_capabilities"] == ["deposit_ledger_event"]
        assert "입출금 사건" in deposit["note"]

    def test_the_existing_shortfall_formula_is_untouched_by_the_sleeve_axis(
        self, dirs, snapshot_path, curve_path,
    ):
        """슬리브 축은 종목 목표 축과 **다른 축**이다 — 기존 부족분 산식에 더해지지 않는다."""
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        body = self._body(dirs, snapshot_path, curve_path)
        seed = body["seed_advice"]

        # 목표 원장이 없으므로 종목 축은 MISSING 그대로 — 슬리브 갭이 그 자리를 채우지 않는다.
        assert seed["status"] == "MISSING" and seed["shortfall_krw"] is None
        assert seed["by_sleeve"]["status"] == "PRESENT"

    # ------------------------------------------------------------------ ⑤ D3 문장
    def test_the_briefing_quotes_regime_targets_and_gaps_with_sourced_numbers(
        self, dirs, snapshot_path, curve_path,
    ):
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        narrative = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]["narrative"]
        text = " ".join(narrative["sentences"])
        facts = {fact["fact_id"]: fact for fact in narrative["facts"]}

        assert narrative["health"] == "VALID" and narrative["self_check"]["passed"] is True
        assert narrative["authority"] == "ADVISORY_ONLY" and narrative["display_only"] is True
        # 3축이 전부 문장에 있다: 국면 · 슬리브 목표 · 갭.
        assert "추세 bull" in text and "변동성 normal" in text
        assert "목표 배치는" in text and "가장 큰 갭" in text
        assert {"regime_trend", "target_swing_pct", "top_gap_pp", "top_gap_krw"} <= set(
            narrative["cited_fact_ids"]
        )
        # 문장의 모든 숫자 토큰 ⊂ 인용 fact 렌더 토큰(자기검증과 같은 규칙을 테스트가 다시 건다).
        allowed = set()
        for fact_id in narrative["cited_fact_ids"]:
            allowed |= set(re.findall(r"\d+(?:\.\d+)?", facts[fact_id]["text"].replace(",", "")))
        used = set(re.findall(r"\d+(?:\.\d+)?", text.replace(",", "")))
        assert used <= allowed, f"인용 근거 없는 숫자: {sorted(used - allowed)}"

    def test_the_briefing_says_pre_build_when_nothing_is_held(
        self, dirs, snapshot_path, curve_path,
    ):
        self._write_plan(curve_path)
        self._write_curve(curve_path, weights=[], open_value=0.0)

        sleeve_plan = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]
        text = " ".join(sleeve_plan["narrative"]["sentences"])

        assert sleeve_plan["build_phase"] == "PRE_BUILD"
        assert "구축 전" in text and "목표 배치는" in text
        # 목표는 그대로 서 있고 갭 = 목표 전액이다(현금은 과다).
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}
        assert rows["CORE"]["gap_pp"] == pytest.approx(rows["CORE"]["target_pct"], abs=0.01)
        assert rows["CASH"]["gap_direction"] == "OVER"

    @pytest.mark.parametrize(
        ("trend", "expect_status", "expect_phrase"),
        [(None, "DEGRADED", "직전 플랜 유지 권고"), ("__missing__", "MISSING", "desk-regime-plan")],
    )
    def test_the_briefing_states_why_the_plan_cannot_give_targets(
        self, dirs, snapshot_path, curve_path, trend, expect_status, expect_phrase,
    ):
        if trend is None:
            self._write_plan(curve_path, trend=None, vol=None)
        self._held(dirs, snapshot_path, curve_path)

        narrative = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]["narrative"]
        text = " ".join(narrative["sentences"])

        assert narrative["health"] == "EMPTY" and narrative["blank_reason"]
        assert narrative["self_check"]["passed"] is True
        assert "배치 목표를 낼 수 없습니다" in text and expect_phrase in text
        # 목표가 없어도 **현재 상태는 말한다**(빈 카드로 접지 않는다).
        assert "실보유는" in text

    def test_a_number_with_no_cited_fact_kills_the_sentences(
        self, dirs, snapshot_path, curve_path, monkeypatch,
    ):
        """자기검증 뮤테이션: 인용 근거 없는 숫자가 문장에 섞이면 문장을 통째로 폐기한다."""
        from stockbot.surface.dashboard import portfolio_reader

        monkeypatch.setitem(portfolio_reader.SLEEVE_PLAN_LABELS, "SWING", "스윙99")
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        narrative = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]["narrative"]

        assert narrative["self_check"]["passed"] is False
        assert narrative["self_check"]["unsourced_tokens"] == ["99"]
        assert narrative["sentences"] == [] and narrative["health"] == "EMPTY"
        assert "자기검증 실패" in narrative["blank_reason"]

    def test_targets_without_a_capital_ledger_are_shown_but_not_called_valid(
        self, dirs, snapshot_path, curve_path,
    ):
        """자본곡선이 없으면 목표는 있어도 갭이 없다 — 부분 결손을 VALID 로 위장하지 않는다."""
        self._write_plan(curve_path)      # 자본곡선 파일은 쓰지 않는다(원장 부재)

        body = self._body(dirs, snapshot_path, curve_path)
        sleeve_plan = body["sleeve_plan"]
        rows = {row["sleeve"]: row for row in sleeve_plan["rows"]}

        assert body["status"] == "MISSING"
        assert sleeve_plan["plan_status"] == "OK"          # 플랜은 멀쩡하다
        assert rows["CORE"]["target_pct"] is not None      # 목표는 그대로 선다
        assert rows["CORE"]["actual_pct"] is None and rows["CORE"]["gap_pp"] is None
        assert rows["CORE"]["blank_reason"] and sleeve_plan["blank_reason"]
        assert sleeve_plan["narrative"]["health"] == "EMPTY"
        assert sleeve_plan["narrative"]["blank_reason"]
        assert "목표 배치는" in " ".join(sleeve_plan["narrative"]["sentences"])

    def test_the_narrative_coverage_numerator_comes_from_the_position_narrative(
        self, dirs, snapshot_path, curve_path,
    ):
        """DK-18 S9-e: 분자는 **포지션 서술 조립기**(VALID 섹션)에서 나오고 화면이 다시 세지 않는다.

        같은 스냅샷을 ``/api/position_narrative`` 로도 읽어 두 표면의 분자가 **행 단위로 같은지**
        대조한다 — 한쪽이 자기 규칙으로 "서술이 있다"를 판정하면 여기서 갈린다(§7-8③).
        """
        self._write_plan(curve_path)
        self._held(dirs, snapshot_path, curve_path)

        client = self._client(dirs, snapshot_path, curve_path)
        health = client.get("/api/portfolio").json()["sleeve_plan"]["narrative_health"]
        narrative_rows = client.get("/api/position_narrative").json()["rows"]

        expected_covered = sum(
            1 for row in narrative_rows if row["coverage"]["filled"] > 0
        )
        expected_entry = sum(
            1 for row in narrative_rows
            if "ENTRY_RATIONALE" in row["coverage"]["filled_sections"]
        )
        assert len(narrative_rows) == 2 and expected_covered == 2

        assert health["denominator_position_count"] == 2
        assert health["basis"] == "POSITION_NARRATIVE_VALID_SECTIONS"
        assert health["assembled_count"] == 2 and health["rejected_count"] == 0
        assert health["denominator_divergence"] is None
        metrics = health["metrics"]
        assert metrics["narrative_coverage"]["numerator"] == expected_covered
        assert metrics["narrative_coverage"]["denominator"] == 2
        assert metrics["narrative_coverage"]["value"] == pytest.approx(
            expected_covered / 2 * 100.0
        )
        assert metrics["entry_rationale_coverage"]["numerator"] == expected_entry
        assert metrics["entry_rationale_coverage"]["value"] == pytest.approx(
            expected_entry / 2 * 100.0
        )
        for name in ("narrative_coverage", "entry_rationale_coverage"):
            assert metrics[name]["definition"] and metrics[name]["unit"] == "%"
            assert metrics[name]["blank_reason"] is None

    def test_the_narrative_coverage_is_blank_not_zero_when_nothing_is_held(
        self, dirs, snapshot_path, curve_path,
    ):
        """분모 0(보유 없음)은 0% 가 아니라 사유다 — 0% 는 "서술을 하나도 못 만들었다"는 뜻이다."""
        self._write_plan(curve_path)
        self._write_curve(curve_path, weights=[], open_value=0.0)
        self._write_snapshot(snapshot_path)

        health = self._body(dirs, snapshot_path, curve_path)["sleeve_plan"]["narrative_health"]

        assert health["denominator_position_count"] == 0
        for name in ("narrative_coverage", "entry_rationale_coverage"):
            assert health["metrics"][name]["value"] is None      # 0 이 아니라 None
            assert health["metrics"][name]["numerator"] is None
            assert "0건" in health["metrics"][name]["blank_reason"]


class TestCoreScreenRoute:
    """SC-2: 장기 편입 후보 스크린 + forward 판정 투영(read-only·결손 정직·편입 경로 아님)."""

    def _client(self, dirs, tmp_path):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir,
            observe_dir=tmp_path / "observe", learning_dir=tmp_path / "learning",
        ))

    def _snapshot(self, tmp_path, *, trading_date="2026-08-03"):
        from stockbot.shared.contracts.core_screen import save_core_screen_snapshot
        from stockbot.strategies.ranking.core_screen import (
            CoreScreenParams,
            ScreenInput,
            build_core_screen,
        )

        inputs = [
            ScreenInput(
                symbol=f"{i:06d}", name=f"종목{i}", board="KOSPI", sector="유통",
                sector_code="1011", market_cap_100m=1_000 + i,
                earnings_yield=0.01 * (30 - i), sales_yield=0.1 * (30 - i),
                book_to_price=0.1 * (30 - i), roe_pct=1.0 * (30 - i),
                operating_yield=0.01 * (30 - i), momentum_12_7=0.01 * (30 - i),
                median_turnover_krw=5e8, close=10_000.0, close_date="20260803",
            )
            for i in range(30)
        ]
        snapshot = build_core_screen(
            inputs, market="KR", trading_date=trading_date,
            generated_at_utc="2026-08-04T05:00:00+00:00", price_asof="20260803",
            momentum_window=("20250721", "20251223"),
            value_asof="20260804", sector_asof="20260804",
            params=CoreScreenParams(top_n=5),
        )
        save_core_screen_snapshot(snapshot, observe_dir=tmp_path / "observe")
        return snapshot

    def test_missing_snapshot_is_honest_blank_not_empty_table(self, dirs, tmp_path):
        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["available"] is False and body["status"] == "MISSING"
        assert "run_core_screen" in body["blank_reason"]
        assert body["rows"] == []
        assert body["forward"]["available"] is False

    def test_corrupt_snapshot_is_unreadable_not_missing(self, dirs, tmp_path):
        target = tmp_path / "observe" / "core_screen" / "KR_2026-08-03.json"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("{broken", encoding="utf-8")

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["status"] == "UNREADABLE"
        assert body["blank_reason"]

    def test_latest_snapshot_projects_top_rows_with_axis_decomposition(self, dirs, tmp_path):
        snapshot = self._snapshot(tmp_path)

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["available"] is True
        assert body["trading_date"] == snapshot.trading_date
        assert body["ranked_count"] == snapshot.ranked_count
        assert body["universe_count"] == 30
        assert len(body["rows"]) == 20  # display 상한(스냅샷은 전 종목 보관)
        first = body["rows"][0]
        assert first["rank"] == 1 and first["symbol"] == snapshot.rows[0].symbol
        assert set(first["family_scores"]) == {"value", "quality_proxy", "momentum"}
        assert first["axis_percentiles"]["earnings_yield"] is not None
        assert first["axis_values"]["earnings_yield"] is not None
        assert first["percentile_basis"] == "SECTOR"
        assert body["design_weight_covered"] == pytest.approx(0.90)
        assert body["missing_design_axes"]

    def test_multiple_dates_render_the_latest(self, dirs, tmp_path):
        self._snapshot(tmp_path, trading_date="2026-07-30")
        self._snapshot(tmp_path, trading_date="2026-08-03")

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["trading_date"] == "2026-08-03"

    def test_pending_forward_horizons_stay_visible_with_reasons(self, dirs, tmp_path):
        from stockbot.learning.measurement.core_screen_forward import (
            build_forward_report,
            save_forward_report,
        )

        snapshot = self._snapshot(tmp_path)
        report = build_forward_report(
            [snapshot], calendar=["20260803"], price_lookup=lambda *a: (),
            generated_at_utc="2026-08-04T05:00:00+00:00", horizons=(5, 21),
        )
        save_forward_report(report, learning_dir=tmp_path / "learning")

        forward = self._client(dirs, tmp_path).get("/api/core_screen").json()["forward"]

        assert forward["available"] is True
        assert [h["horizon_days"] for h in forward["horizons"]] == [5, 21]
        assert all(h["measured"] is False for h in forward["horizons"])
        assert all("미도래" in h["pending_reason"] for h in forward["horizons"])

    def test_route_is_read_only(self, dirs, tmp_path):
        assert self._client(dirs, tmp_path).post("/api/core_screen").status_code == 405

    def _forward_doc(self, tmp_path, evaluations):
        """판정 진행도 전용 fixture — 측정 완료 리포트를 파일 형상 그대로 놓는다.

        실제 MEASURED 리포트를 만들려면 21거래일 캘린더 + 종목별 가격 lookup 이 필요하다.
        여기서 재려는 것은 **월 환산 카운트 규칙** 하나이므로, producer 가 쓰는 스키마를 그대로
        놓고 reader 의 셈만 고정한다(계약 키가 바뀌면 이 테스트가 먼저 깨진다)."""
        from stockbot.learning.measurement.core_screen_forward import CORE_SCREEN_FORWARD_SCHEMA
        from stockbot.shared.paths import core_screen_forward_path

        path = core_screen_forward_path(tmp_path / "learning")
        path.parent.mkdir(parents=True, exist_ok=True)
        write_json(path, {
            "schema": CORE_SCREEN_FORWARD_SCHEMA, "market": "KR",
            "generated_at_utc": "2026-08-04T05:00:00+00:00",
            "horizons": [5, 21, 63], "control_size": 50, "calendar_last_date": "20260803",
            "screen_count": len(evaluations), "measured_cell_count": 0,
            "evaluations": evaluations,
        })
        return path

    def _evaluation(self, screen_date, *, status="MEASURED", rank_ic=0.03, layer="L1"):
        return {
            "market": "KR", "screen_date": screen_date,
            "entry_date": screen_date.replace("-", ""),
            "cross_section_size": 2289, "ineligible_count": 0, "deep_cross_section_size": 0,
            "top_symbols": [], "control_symbols": [], "blank_reason": "",
            "horizons": [{
                "horizon_days": 21, "status": status, "exit_date": "", "pending_reason": "",
                "cross_sections": ([] if rank_ic is None else [{
                    "basis": "NEXT_OPEN_TO_CLOSE", "score_layer": layer, "rank_ic": rank_ic, "n": 2289,
                }]),
                "cells": [], "spreads": {},
            }],
        }

    def test_forward_progress_counts_months_not_screen_days(self, dirs, tmp_path):
        """SC-5 D: 진행도 분자 = **월 환산 독립관측**이지 등재일 수가 아니다.

        §SC-2 판정 계약 2항: "겹치는 21일 창은 서로 독립이 아니므로 월 1개 관측으로 환산해 센다."
        같은 달에 세 번 돌린 스크린을 3으로 세면 축적이 3배로 과대 보고된다."""
        self._snapshot(tmp_path)
        self._forward_doc(tmp_path, [
            self._evaluation("2026-06-01"),
            self._evaluation("2026-06-15"),
            self._evaluation("2026-07-01"),
        ])

        forward = self._client(dirs, tmp_path).get("/api/core_screen").json()["forward"]

        assert forward["screen_count"] == 3
        assert forward["observed_monthly_observations"] == 2
        assert forward["observed_months"] == ["2026-06", "2026-07"]
        assert forward["required_monthly_observations"] == 12

    def test_forward_progress_excludes_pending_and_ic_less_horizons(self, dirs, tmp_path):
        """미도래(PENDING)와 "측정은 됐으나 primary IC 가 비어 있는" 달은 진행도로 세지 않는다.

        세면 표본 없는 달까지 축적으로 계산돼 "곧 판정 가능"이라는 거짓 진도가 나온다."""
        self._snapshot(tmp_path)
        self._forward_doc(tmp_path, [
            self._evaluation("2026-06-01", status="PENDING"),
            self._evaluation("2026-07-01", rank_ic=None),
            self._evaluation("2026-08-01", layer="L2"),      # 2층은 primary 가 아니다
            self._evaluation("2026-09-01"),
        ])

        forward = self._client(dirs, tmp_path).get("/api/core_screen").json()["forward"]

        assert forward["observed_months"] == ["2026-09"]
        assert forward["observed_monthly_observations"] == 1

    def test_forward_progress_is_zero_on_the_real_pending_shape(self, dirs, tmp_path):
        """스크린을 막 시작한 상태(전 지평 PENDING)의 진행도는 0 — 등재일 1개를 관측으로 세지 않는다."""
        from stockbot.learning.measurement.core_screen_forward import (
            build_forward_report,
            save_forward_report,
        )

        snapshot = self._snapshot(tmp_path)
        save_forward_report(
            build_forward_report(
                [snapshot], calendar=["20260803"], price_lookup=lambda *a: (),
                generated_at_utc="2026-08-04T05:00:00+00:00", horizons=(5, 21),
            ),
            learning_dir=tmp_path / "learning",
        )

        forward = self._client(dirs, tmp_path).get("/api/core_screen").json()["forward"]

        assert forward["screen_count"] == 1
        assert forward["observed_monthly_observations"] == 0
        assert forward["observed_months"] == []

    def test_route_exposes_vintage_effective_exposure_and_flags(self, dirs, tmp_path):
        """검수 F3/F7/F8/F21: 화면이 재무 vintage·실효 노출·의심 태그를 읽을 수 있어야 한다."""
        self._snapshot(tmp_path)

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["effective_axis_exposure"]["price_yield"] == pytest.approx(0.5833, abs=1e-3)
        assert body["fiscal_vintage_summary"]
        assert body["fiscal_vintage_summary"][0]["share_pct"] == 100.0
        first = body["rows"][0]
        assert "fiscal_period_end" in first and "months_accumulated" in first
        assert isinstance(first["flags"], list)

    def test_forward_projection_marks_the_primary_horizon_and_cross_section(
        self, dirs, tmp_path,
    ):
        """검수 F15/F16: 화면 헤드라인이 계약의 primary(+21일·익일시가·전 단면 IC)를 가리킨다."""
        from stockbot.learning.measurement.core_screen_forward import (
            build_forward_report,
            save_forward_report,
        )

        snapshot = self._snapshot(tmp_path)
        report = build_forward_report(
            [snapshot], calendar=["20260803"], price_lookup=lambda *a: (),
            generated_at_utc="2026-08-04T05:00:00+00:00", horizons=(5, 21),
        )
        save_forward_report(report, learning_dir=tmp_path / "learning")

        forward = self._client(dirs, tmp_path).get("/api/core_screen").json()["forward"]

        assert forward["primary_horizon_days"] == 21
        assert forward["primary_basis"] == "NEXT_OPEN_TO_CLOSE"
        assert forward["required_monthly_observations"] == 12
        primary = [h for h in forward["horizons"] if h["is_primary"]]
        assert len(primary) == 1 and primary[0]["horizon_days"] == 21
        assert "cross_section_next_open" in primary[0]

    # ── SC-3: 2층(DART 정본 재무) 병합 ────────────────────────────────────────
    def _deep(self, tmp_path, snapshot, *, count=5, trading_date=None):
        """1층 상위 N 을 2층으로 다시 잰 스냅샷 — 순위를 **뒤집어** 병합이 실제로 먹는지 본다."""
        from stockbot.shared.contracts.core_screen_deep import (
            DEEP_ALL_AXES,
            DEEP_ALL_FAMILIES,
            DEEP_FLAG_ANNUALIZATION_CORRECTED,
            TRIGGER_CREATED,
            CoreScreenDeepRow,
            CoreScreenDeepSnapshot,
            DeepAnalysisTrigger,
            DeepFinancialProvenance,
            save_core_screen_deep_snapshot,
        )

        symbols = [row.symbol for row in snapshot.rows[:count]]
        rows = tuple(
            CoreScreenDeepRow(
                symbol=symbol, name=f"종목{symbol}", board="KOSPI", sector="유통",
                sector_code="1011",
                composite_score=float(60 + index),   # 1층과 정반대 순서(중위권으로 강등)
                family_scores=dict.fromkeys(DEEP_ALL_FAMILIES, 50.0),
                axis_percentiles=dict.fromkeys(DEEP_ALL_AXES, 50.0),
                axis_values=dict.fromkeys(DEEP_ALL_AXES, 0.1),
                axis_basis=dict.fromkeys(DEEP_ALL_AXES, "L1_SECTOR"),
                axis_population=dict.fromkeys(DEEP_ALL_AXES, 30),
                provenance=DeepFinancialProvenance(
                    statement_scope="CFS", ttm_method="YTD(2026 11013, 3M) + FY2025 - prior YTD(3M)",
                    latest_receipt_no="20260515000001", annual_fiscal_year=2025,
                ),
                layer1_score=snapshot.rows[index].composite_score,
                layer1_rank=index + 1,
                layer1_earnings_yield=2.7, layer1_book_to_price=16.9,
                controlling_interest_ratio=0.18,
                flags=(DEEP_FLAG_ANNUALIZATION_CORRECTED,),
            )
            for index, symbol in enumerate(symbols)
        )
        deep = CoreScreenDeepSnapshot(
            market="KR", trading_date=trading_date or snapshot.trading_date,
            generated_at_utc="2026-08-04T06:00:00+00:00", price_asof=snapshot.price_asof,
            layer1_trading_date=snapshot.trading_date,
            weights=dict.fromkeys(DEEP_ALL_FAMILIES, 0.25),
            requested_symbols=tuple(symbols),
            rows=tuple(sorted(rows, key=lambda r: -r.composite_score)),
            triggers=(
                DeepAnalysisTrigger(
                    symbol=symbols[0], name="종목", state=TRIGGER_CREATED,
                    reason="durable_analysis_missing", request_id="analyze-1",
                ),
            ),
            budget_calls_used=30, budget_call_cap=100,
        )
        save_core_screen_deep_snapshot(deep, observe_dir=tmp_path / "observe")
        return deep

    def test_deep_layer_merges_and_reorders_rows_with_both_scores_visible(self, dirs, tmp_path):
        """정본 점수가 있으면 그것으로 다시 세운다 — 1층 순위는 행에 남아 신구가 병기된다."""
        snapshot = self._snapshot(tmp_path)
        deep = self._deep(tmp_path, snapshot)

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["deep"]["available"] is True
        assert body["deep"]["ranked_count"] == deep.ranked_count
        assert body["deep"]["design_weight_covered"] == pytest.approx(1.0)
        layers = {row["score_layer"] for row in body["rows"]}
        assert layers == {"L1", "L2"}
        # 1층 1위(2층 점수 최하)는 표 상단에서 밀려난다.
        top_symbols = [row["symbol"] for row in body["rows"][:5]]
        assert snapshot.rows[0].symbol not in top_symbols
        merged = {row["symbol"]: row for row in body["rows"]}
        moved = merged[snapshot.rows[0].symbol]
        assert moved["score_layer"] == "L2"
        assert moved["deep"]["layer1_rank"] == 1
        assert moved["deep"]["layer1_earnings_yield"] == pytest.approx(2.7)
        assert moved["deep"]["provenance"]["ttm_method"].startswith("YTD(")
        assert moved["effective_score"] == pytest.approx(moved["deep"]["composite_score"])

    def test_deep_layer_from_another_trading_date_is_not_merged(self, dirs, tmp_path):
        """어긋난 날짜의 2층을 얹으면 어제 재무로 오늘 순위를 바꾸게 된다 — 사유를 내고 1층만 쓴다."""
        snapshot = self._snapshot(tmp_path)
        self._deep(tmp_path, snapshot, trading_date="2026-07-30")

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["deep"]["available"] is False
        assert "병합하지 않았" in body["deep"]["blank_reason"]
        assert {row["score_layer"] for row in body["rows"]} == {"L1"}
        assert body["rows"][0]["symbol"] == snapshot.rows[0].symbol

    def test_missing_deep_layer_is_honest_not_silent(self, dirs, tmp_path):
        self._snapshot(tmp_path)

        body = self._client(dirs, tmp_path).get("/api/core_screen").json()

        assert body["deep"]["available"] is False
        assert "run_core_screen_deep" in body["deep"]["blank_reason"]
        assert all(row["deep"] is None for row in body["rows"])

    def test_auto_analysis_triggers_are_surfaced_with_reasons(self, dirs, tmp_path):
        snapshot = self._snapshot(tmp_path)
        self._deep(tmp_path, snapshot)

        deep = self._client(dirs, tmp_path).get("/api/core_screen").json()["deep"]

        assert deep["triggered_count"] == 1
        assert deep["triggers"][0]["state"] == "CREATED"
        assert deep["triggers"][0]["reason"] == "durable_analysis_missing"


class TestUniverseSearchAndAnalyzeMarket:
    """SU-1 미장 경로 개방 — 검색이 KR+US 마스터를 합류하고, 분석 요청이 시장을 실어 보낸다.

    두 마스터 다 **디스크 캐시 직독**이다(대시보드는 keyless·무네트워크). 미장 마스터의 producer 는
    분석 워커(``refresh_us_universe_master``)이고, 여기서는 그 산출 형상만 고정한다.
    """

    def _us_master(self, state_dir):
        write_json(state_dir / "us_universe_master.json", {
            "schema_version": "us_universe_master.v1",
            "source": "nasdaqtrader_symbol_directory",
            "source_date": "20260805",
            "fetched_at_utc": "2026-08-05T09:00:00+00:00",
            "counts": {"kept": 2},
            "symbols": [
                {
                    "symbol": "AAPL", "name": "Apple Inc. - Common Stock",
                    "name_ko": "애플", "name_en": "APPLE INC", "exchange": "NASDAQ",
                },
                {"symbol": "BRK.A", "name": "Berkshire Hathaway Class A", "exchange": "NYSE"},
            ],
        })

    def _kr_master(self, state_dir):
        write_json(state_dir / "kis_sector_master.json", {
            "markets": {"KOSPI": {"005930": ["삼성전자", "013"]}},
        })

    def test_search_merges_both_markets_and_labels_each_row(self, client, dirs):
        state_dir, _ = dirs
        self._kr_master(state_dir)
        self._us_master(state_dir)

        body = client.get("/api/universe/search", params={"q": "AAPL"}).json()
        rows = body["results"]
        assert [row["code"] for row in rows] == ["AAPL"]
        assert rows[0]["analysis_market"] == "US"
        assert rows[0]["market"] == "NASDAQ"
        assert body["universe_count"] == 3  # KR 1 + US 2

        kr = client.get("/api/universe/search", params={"q": "005930"}).json()["results"]
        assert kr[0]["analysis_market"] == "KR" and kr[0]["market"] == "KOSPI"

    def test_us_ticker_search_is_case_insensitive(self, client, dirs):
        state_dir, _ = dirs
        self._us_master(state_dir)

        rows = client.get("/api/universe/search", params={"q": "aapl"}).json()["results"]
        assert [row["code"] for row in rows] == ["AAPL"]

    def test_us_korean_and_english_names_search_the_same_stock(self, client, dirs):
        state_dir, _ = dirs
        self._us_master(state_dir)

        for query in ("애플", "Apple", "APPLE INC"):
            rows = client.get("/api/universe/search", params={"q": query}).json()["results"]
            assert [row["code"] for row in rows] == ["AAPL"]
            assert rows[0]["name"] == "애플"
            assert rows[0]["name_en"] == "APPLE INC"

    def test_missing_us_master_names_the_reason_and_keeps_kr_search(self, client, dirs):
        state_dir, _ = dirs
        self._kr_master(state_dir)

        body = client.get("/api/universe/search", params={"q": "AAPL"}).json()
        assert body["results"] == []
        assert "us_universe_master.json" in body["blank_reason"]
        kr = client.get("/api/universe/search", params={"q": "삼성"}).json()["results"]
        assert [row["code"] for row in kr] == ["005930"]

    def test_analyze_request_carries_the_market_into_the_job(self, client, dirs):
        state_dir, _ = dirs
        res = client.post(
            "/api/stock/analyze", json={"symbol": "aapl", "name": "Apple", "market": "US"},
        )
        body = res.json()
        assert res.status_code == 200 and body["ok"] is True
        assert body["market"] == "US" and body["symbol"] == "AAPL"
        jobs = list((state_dir / "analysis_jobs").glob("*.json"))
        assert len(jobs) == 1
        payload = json.loads(jobs[0].read_text(encoding="utf-8"))
        assert payload["market"] == "US" and payload["symbol"] == "AAPL"

    def test_analyze_request_defaults_to_kr(self, client, dirs):
        state_dir, _ = dirs
        res = client.post("/api/stock/analyze", json={"symbol": "005930", "name": "삼성전자"})
        assert res.json()["market"] == "KR"
        payload = json.loads(
            next((state_dir / "analysis_jobs").glob("*.json")).read_text(encoding="utf-8")
        )
        assert payload["market"] == "KR"

    def test_market_symbol_mismatch_is_refused_with_the_contract_reason(self, client, dirs):
        state_dir, _ = dirs
        res = client.post("/api/stock/analyze", json={"symbol": "005930", "market": "US"})
        assert res.status_code == 400
        assert "US symbol" in res.json()["error"]
        assert not list((state_dir / "analysis_jobs").glob("*.json"))


# ── DK-4 슬라이스 3: 커맨드 팔레트 · 최근 종목 동선 · 수급 표기 ─────────────────
_DESK_HTML_PATH = Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"


def _desk_html() -> str:
    return _DESK_HTML_PATH.read_text(encoding="utf-8")


def _js_block_containing(html: str, needle: str) -> str:
    """``needle`` 이 든 인라인 script 블록 1개. 팔레트 검증을 그 블록으로 좁힌다."""
    blocks = [b for b in re.findall(r"<script[^>]*>(.*?)</script>", html, re.S) if needle in b]
    assert len(blocks) == 1, f"{needle!r} 를 담은 script 블록이 {len(blocks)}개 — 셀렉터/구조 확인"
    return blocks[0]


def _js_function_src(html: str, name: str) -> str:
    """``function <name>(...){...}`` 선언 전문(본문만 주는 ``_js_function_body`` 와 달리 실행 가능)."""
    start = html.find(f"\nfunction {name}(")
    assert start >= 0, f"desk.html 에 {name} 함수가 없다"
    header_end = html.find("{", html.find(")", start))
    return html[start + 1 : header_end] + _js_function_body(html, name)


def _js_var_src(html: str, name: str) -> str:
    """``var <NAME>={...};`` 최상위 객체 리터럴 선언 전문(라벨 맵을 vm 에 함께 싣는다)."""
    start = html.find(f"\nvar {name}=")
    assert start >= 0, f"desk.html 에 var {name} 이 없다"
    open_brace = html.find("{", start)
    end = _js_block_at(html, open_brace)
    assert end > 0, f"var {name} 의 중괄호가 닫히지 않는다"
    return html[start + 1 : end + 1] + ";"


# 지연 분석 본문 판독 런타임 검증용 스텁(S13-3). 브라우저 없이 상태기계만 실행한다 —
# fetch 는 **동기 thenable** 로 흉내내 '요청 중(LOADING)'과 '도착 후(READY)'를 한 프로세스에서
# 관찰한다. 데스크의 다른 블록(렌더·차트)은 넣지 않는다.
_LAZY_ANALYSIS_VM_STUBS = """
var _fetchCalls=[], _resolveFetch=null;
function SyncP(){ this.settled=false; this.value=undefined; this.cbs=[]; }
SyncP.prototype.then=function(cb){
  var next=new SyncP(), self=this;
  var run=function(v){ next.settle(cb(v)); };
  if(self.settled) run(self.value); else self.cbs.push(run);
  return next;
};
SyncP.prototype.catch=function(){ return this; };
SyncP.prototype.settle=function(v){
  var self=this;
  if(v && typeof v.then==='function'){ v.then(function(x){ self.settle(x); }); return; }
  self.settled=true; self.value=v;
  var cbs=self.cbs; self.cbs=[]; cbs.forEach(function(f){ f(v); });
};
function fetch(url){
  _fetchCalls.push(url);
  var p=new SyncP();
  _resolveFetch=function(response){ p.settle(response); };
  return p;
}
function jsonResponse(status, payload){
  return {status:status, json:function(){ var q=new SyncP(); q.settle(payload); return q; }};
}
function marketOf(){ return 'KR'; }
function findAnalysis(code){
  return {symbol:code, market:'KR', analysis_id:'summary-id',
          context:{screen:{deep:{rank:3}}}, full:{news:[{title:'n'}]}};
}
"""

_LAZY_ANALYSIS_VM_CASE = """
var out={};
ensureAnalysisDetail('005930', function(s){ out.cb1=s.state; });
ensureAnalysisDetail('005930', function(s){ out.cb2=s.state; });
out.fetchCount=_fetchCalls.length;
out.url=_fetchCalls[0];
out.loading=_anlDetail['005930'].state;
out.idWhileLoading=analysisIdFor('005930');
_resolveFetch(jsonResponse(200, {ok:true, symbol:'005930', market:'KR',
  analysis_id:'durable-id', revision:'r1', evidence_set_id:'e1',
  quick:{identity:{sector:'전기전자'}},
  full:{disclosures:[{receipt_no:'1'}], financial_periods:[{eps:5500.0}]}}));
out.state=_anlDetail['005930'].state;
out.cbCount=[out.cb1,out.cb2].filter(function(v){return v==='READY';}).length;
var row=analysisDetailRow('005930');
out.keptContext=row.context.screen.deep.rank;
out.bodyRows=row.full.disclosures.length;
out.eps=row.full.financial_periods[0].eps;
out.analysisId=analysisIdFor('005930');
invalidateAnalysisDetail('005930');
out.afterInvalidate=(_anlDetail['005930']===undefined);
out.idFallback=analysisIdFor('005930');
ensureAnalysisDetail('000660', function(s){ out.errState=s.state; out.errText=s.error; });
_resolveFetch(jsonResponse(404, {ok:false, error_code:'ANALYSIS_NOT_FOUND', error:'없음'}));
out.errCached=_anlDetail['000660'].state;
out.fetchTotal=_fetchCalls.length;
JSON.stringify(out);
"""


# 팔레트 런타임 검증용 스텁 — 브라우저 없이 node vm 안에서 이 블록만 실제로 실행한다.
# 데스크의 다른 블록(차트·스냅샷 렌더)은 넣지 않는다: 팔레트가 밖에서 무엇을 부르는지
# (nav · openAnalysis · universeSearch · rememberUniverseRow) 를 스텁으로 고정해 그 계약을 잠근다.
_PALETTE_VM_STUBS = """
var window={};
var _names={}, _mkts={};
var navCalls=[], openCalls=[], searchCalls=[];
function nav(v){ navCalls.push(v); }
function openAnalysis(c){ openCalls.push(c); }
function esc(s){ return String(s==null?'':s); }
function rememberUniverseRow(row){
  if(!row||!row.code) return;
  _names[row.code]=row.name; _mkts[row.code]=(row.analysis_market==='US')?'US':'KR';
}
var UNIVERSE_ROWS=[{code:'005930',name:'삼성전자',market:'KOSPI',analysis_market:'KR'}];
function universeSearch(q,limit){
  searchCalls.push([q,limit]);
  var d={results:UNIVERSE_ROWS};
  return {then:function(f){ f(d); return {catch:function(){ return this; }}; }};
}
var _store={};
var localStorage={
  getItem:function(k){ return Object.prototype.hasOwnProperty.call(_store,k)?_store[k]:null; },
  setItem:function(k,v){ _store[k]=String(v); }
};
function _el(id){ return {id:id, hidden:true, value:'', innerHTML:'', focused:false, attrs:{}, events:{},
  focus:function(){ this.focused=true; },
  setAttribute:function(k,v){ this.attrs[k]=v; },
  addEventListener:function(t,f){ (this.events[t]=this.events[t]||[]).push(f); }}; }
var _els={palette:_el('palette'), palInput:_el('palInput'), palList:_el('palList'),
          recentChips:_el('recentChips')};
function $(id){ return _els[id]||null; }
var document={ events:{},
  addEventListener:function(t,f){ (this.events[t]=this.events[t]||[]).push(f); },
  getElementById:function(id){ return _els[id]||null; } };
function fireKey(k, opts){
  opts=opts||{};
  var e={key:k, target:opts.target||{}, ctrlKey:!!opts.ctrlKey, metaKey:!!opts.metaKey,
         altKey:false, prevented:false, preventDefault:function(){ this.prevented=true; }};
  (document.events.keydown||[]).forEach(function(f){ f(e); });
  return e;
}
"""

# 실행 시나리오 — 열기/닫기 · 화면 필터 · Enter 실행 · 종목 검색 · 최근 원장 저장·복원·상한.
# 디바운스 타이머는 기다리지 않고 palSearchSymbols 를 직접 부른다(타이밍이 아니라 경로 검증).
_PALETTE_VM_CASE = """
var out={};
out.closedInitially=$('palette').hidden;
fireKey('k',{ctrlKey:true, target:{tagName:'INPUT'}});
fireKey('/',{target:{tagName:'TEXTAREA'}});
out.blockedWhileTyping=$('palette').hidden;
var ev=fireKey('k',{ctrlKey:true, target:{tagName:'BODY'}});
out.openedHidden=$('palette').hidden;
out.openedPrevented=ev.prevented;
out.inputFocused=$('palInput').focused;
out.emptyItems=_palItems.map(function(i){ return i.kind+':'+(i.view||i.code); });
palQuery('스캔');
out.filteredViews=_palItems.map(function(i){ return i.view; });
fireKey('Enter',{target:{tagName:'INPUT', id:'palInput'}});
out.navCalls=navCalls.slice();
out.closedAfterExec=$('palette').hidden;
out.palIsOpen=palIsOpen();
openPalette();
palQuery('삼성');
palSearchSymbols('삼성', _palSeq);
out.searchCalls=searchCalls.slice();
out.symbolCodes=_palItems.filter(function(i){ return i.kind==='symbol'; }).map(function(i){ return i.code; });
var si=-1; for(var i=0;i<_palItems.length;i++){ if(_palItems[i].kind==='symbol'){ si=i; break; } }
palExec(si);
out.openCalls=openCalls.slice();
out.rememberedName=_names['005930']||null;
deskRecentPush('005930','삼성전자','KR');
deskRecentPush('AAPL','애플','US');
out.stored=JSON.parse(_store['desk_recent_symbols']||'null');
out.chipHtml=$('recentChips').innerHTML;
openPalette();
out.recentFirst=_palItems.slice(0,2).map(function(i){ return i.code; });
fireKey('ArrowDown',{target:{tagName:'INPUT', id:'palInput'}});
out.idxAfterDown=_palIdx;
fireKey('ArrowUp',{target:{tagName:'INPUT', id:'palInput'}});
fireKey('ArrowUp',{target:{tagName:'INPUT', id:'palInput'}});
out.idxWraps=_palIdx;
fireKey('Escape',{target:{tagName:'INPUT', id:'palInput'}});
out.closedAfterEsc=$('palette').hidden;
['A1','A2','A3','A4','A5','A6'].forEach(function(c){ deskRecentPush(c,c,'KR'); });
out.capped=JSON.parse(_store['desk_recent_symbols']).map(function(x){ return x.code; });
JSON.stringify(out);
"""


class TestDeskCommandPalette:
    """Ctrl+K / '/' 커맨드 팔레트 — 화면 8개 + 종목 검색을 한 입력에서 연다.

    데스크에는 이미 숫자 단축키(레일)와 상단 종목 검색창이 따로 있었고 둘을 잇는 입구가 없었다.
    팔레트는 **새 데이터원을 만들지 않는다** — 화면은 NAV/NAV_LABEL, 종목은 종목검색 화면과 같은
    ``universeSearch()`` 하나를 부른다. 이 클래스는 그 재사용과 키 소유권 계약을 잠근다.
    """

    def test_rail_labels_and_nav_label_table_do_not_drift(self):
        """레일 버튼 라벨 = NAV_LABEL 값. 어긋나면 같은 화면이 두 이름으로 불린다."""
        html = _desk_html()
        rail = re.findall(
            r'<button class="navitem[^"]*" data-nav="(\w+)"(?: data-primary="1")? type="button">'
            r'<span class="glyph">[^<]*</span><span>([^<]+)</span><span class="k">([^<]*)</span>',
            html,
        )
        assert len(rail) == 8, f"레일 항목 수 {len(rail)} — NAV 와 함께 갱신됐는지 확인"

        table_src = re.search(r"var NAV_LABEL = \{(.*?)\};", html, re.S).group(1)
        table = dict(re.findall(r"(\w+):'([^']+)'", table_src))
        assert {view: label for view, label, _ in rail} == table

        nav_src = re.search(r"var NAV = \[(.*?)\];", html).group(1)
        order = re.findall(r"'([a-z]+)'", nav_src)
        assert [view for view, _, _ in rail] == order
        # 배지 키 = 단축키 핸들러 규칙(화면 8개 = 1~8)과 같은 SSOT
        expected_keys = [str(i + 1) for i in range(8)]
        assert [key for _, _, key in rail] == expected_keys
        # 모바일 하단 탭바 4칸 + 더보기 — 레일 마크업 하나가 두 형태를 모두 소유한다.
        primary = re.findall(r'data-nav="(\w+)" data-primary="1"', html)
        assert primary == ["brief", "auto", "scan", "portfolio"]
        assert 'class="navmore" id="navMoreBtn"' in html

    def test_palette_markup_is_a_labelled_dialog_with_a_listbox(self):
        html = _desk_html()
        markup = re.search(r'<div class="pal" id="palette".*?</div>\n</div>', html, re.S).group(0)
        assert 'role="dialog"' in markup and 'aria-modal="true"' in markup
        assert 'aria-label="커맨드 팔레트"' in markup
        assert 'id="palInput"' in markup and 'aria-label="화면 이동·종목 검색 커맨드 입력"' in markup
        assert 'id="palList"' in markup and 'role="listbox"' in markup
        assert "hidden" in markup                       # 기본 닫힘
        block = _js_block_containing(html, "function openPalette(")
        assert 'role="option"' in block and "aria-selected=" in block
        assert "aria-activedescendant" in block

    def test_palette_layer_sits_above_toast_and_below_splash(self):
        """z-index 는 기존 체계 위 — 새 축을 만들지 않는다(툴팁 5 · toast 60 · splash 200)."""
        html = _desk_html()
        pal = re.search(r"\.pal\{[^}]*z-index:(\d+)", html).group(1)
        toast = re.search(r"\.toast\{[^}]*z-index:(\d+)", html).group(1)
        splash = re.search(r"\.splash\{[^}]*z-index:(\d+)", html).group(1)
        assert int(toast) < int(pal) < int(splash)

    def test_palette_reuses_the_existing_search_and_open_paths(self):
        """새 API·사본 금지: 팔레트 블록은 fetch 를 직접 부르지 않고 기존 함수만 쓴다."""
        html = _desk_html()
        block = _js_block_containing(html, "function openPalette(")
        assert "universeSearch(" in block and "openAnalysis(" in block and "nav(it.view)" in block
        assert "fetch(" not in block and "/api/" not in block
        assert "http://" not in block and "https://" not in block
        # 종목검색 화면도 같은 함수를 부른다(라우트 문자열은 universeSearch 한 곳에만 있다)
        search_src = _js_function_body(html, "doUniverseSearch")
        assert "universeSearch(q, 30)" in search_src and "fetch(" not in search_src
        assert html.count("/api/universe/search") == 1

    def test_palette_owns_keys_while_open_and_restores_screen_shortcuts(self):
        html = _desk_html()
        block = _js_block_containing(html, "function openPalette(")
        assert "if(palIsOpen()) return;" in html            # 기존 화면 단축키 핸들러의 양보
        # 팔레트 키 처리는 document 한 곳(입력에도 달면 ↑↓ 이 두 번 먹는다)
        assert block.count("addEventListener('keydown'") == 1
        assert "t.tagName==='INPUT'||t.tagName==='TEXTAREA'" in block   # 입력 중 발동 금지
        assert "e.key==='k'||e.key==='K'" in block and "e.key==='/'" in block

    def test_recent_symbols_use_one_ledger_for_chips_and_palette(self):
        html = _desk_html()
        block = _js_block_containing(html, "function openPalette(")
        assert block.count("PAL_RECENT_KEY='desk_recent_symbols'") == 1
        assert html.count("desk_recent_symbols") == 1        # 원장 키는 한 자리
        assert "PAL_RECENT_MAX=5" in block
        assert 'id="recentChips"' in html and "function renderRecentChips(" in block
        assert "deskRecentPush(code, name, mkt);" in _js_function_body(html, "openAnalysis")
        assert "@media (max-width:1180px){ .recent-chips{display:none;} }" in html

    def test_palette_shortcut_hint_rides_the_existing_rail_note(self):
        html = _desk_html()
        note = re.search(r'id="railNote">([^<]+)<', html).group(1)
        assert "Ctrl+K" in note and "팔레트" in note

    def test_palette_behaviour_in_node_vm(self, tmp_path):
        """스텁 DOM/localStorage 위에서 팔레트 블록을 실제로 실행한다(브라우저 없이).

        문자열 검사만으로는 "열림/닫힘·필터·Enter 실행·최근 저장"이 실제로 동작하는지 알 수 없다.
        node 부재면 skip(없는 검증을 통과로 적지 않는다 — 원칙 G)."""
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 팔레트 런타임 검증 미실행(거짓 통과 방지 skip)")

        html = _desk_html()
        block = _js_block_containing(html, "function openPalette(")
        nav_src = re.search(r"var NAV = \[.*?\];", html, re.S).group(0)
        label_src = re.search(r"var NAV_LABEL = \{.*?\};", html, re.S).group(0)
        alias_src = re.search(r"var NAV_ALIAS = \{.*?\};", html, re.S).group(0)
        keyhint_src = re.search(r"function navKeyHint\(i\)\{[^\n]*\}", html).group(0)

        prelude = (
            nav_src + "\n" + label_src + "\n" + alias_src + "\n" + keyhint_src + "\n"
            + _PALETTE_VM_STUBS
        )
        src = tmp_path / "desk_palette_case.js"
        src.write_text(prelude + "\n;\n" + block + "\n;\n" + _PALETTE_VM_CASE, encoding="utf-8")
        driver = tmp_path / "run_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const src=fs.readFileSync(process.argv[2],'utf8');\n"
            "const sandbox={setTimeout, clearTimeout, console};\n"
            "const res=vm.runInNewContext(src, vm.createContext(sandbox), "
            "{filename:'desk_palette.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"팔레트 런타임 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        assert out["closedInitially"] is True
        assert out["blockedWhileTyping"] is True          # 입력 포커스 중엔 발동 금지
        assert out["openedHidden"] is False and out["openedPrevented"] is True
        assert out["inputFocused"] is True
        # 빈 입력 = 최근(아직 없음) + 화면 11개
        assert out["emptyItems"] == [
            f"screen:{v}"
            for v in ["brief", "auto", "scan", "portfolio", "search", "account", "system", "brain"]
        ]
        # 폐기된 옛 이름('스캔')으로도 현행 화면(시장 후보)이 잡힌다 — NAV_ALIAS 검색축.
        assert out["filteredViews"] == ["scan"]           # 한글 라벨·별칭 부분일치
        assert out["navCalls"] == ["scan"]                # Enter = 그 화면으로 이동
        assert out["closedAfterExec"] is True and out["palIsOpen"] is False
        assert out["searchCalls"] == [["삼성", 8]]        # 기존 검색 함수 재사용
        assert out["symbolCodes"] == ["005930"]
        assert out["openCalls"] == ["005930"]             # 종목 = 기존 분석 열기 경로
        assert out["rememberedName"] == "삼성전자"        # 검색 결과의 이름·시장을 기억
        assert [r["code"] for r in out["stored"]] == ["AAPL", "005930"]
        assert "AAPL" in out["chipHtml"] and "삼성전자" in out["chipHtml"]
        assert out["recentFirst"] == ["AAPL", "005930"]   # 빈 입력에 최근 항목 우선
        assert out["idxAfterDown"] == 1 and out["idxWraps"] == 9
        assert out["closedAfterEsc"] is True
        assert out["capped"] == ["A6", "A5", "A4", "A3", "A2"]   # 최근 5개만 유지


class TestDeskMarketFlowHonesty:
    """시장 수급 표기 — 무표기 숫자는 오독을 만든다(잠정/확정 · 외국인 정의 2종 · 대금 vs 수량).

    화면이 읽는 원장은 KIS 시장 투자자 순매수(FHPTJ04040000) 완료 거래일 시계열 하나이고,
    상태는 외국인 순매수 20일 z-score 분류다. 그 사실과 as-of 거래일을 값 옆에 붙인다.
    """

    def test_flow_rows_carry_state_asof_and_source(self):
        body = _js_function_body(_desk_html(), "krFlowRowsHtml")
        assert "r.flow_asof_session" in body and "기준 " in body
        assert "r.source" in body
        assert "KR_FLOW_STATE_KO" in body and "foreign_net_z20" in body

    def test_basis_label_states_the_daily_confirmed_contract(self):
        html = _desk_html()
        note = re.search(r"var KR_FLOW_BASIS_NOTE=(.*?);\n", html, re.S).group(1)
        assert "FHPTJ04040000" in note and "일별·확정" in note
        assert "장중 잠정치 아님" in note
        assert "z-score" in note and "금액 아님" in note
        # 외국인 집계 정의는 KIS 응답에 없다 — 확인한 것만 말한다
        assert "미확인" in note

    def test_krw_labelled_share_count_fields_are_not_rendered_as_money(self):
        """foreign_cum{5,20}_krw 는 이름과 달리 주식수다(provider docstring 실측) — 표시 금지."""
        html = _desk_html()
        assert "foreign_cum5_krw" not in html and "foreign_cum20_krw" not in html

    def test_board_card_and_brief_share_one_flow_renderer(self):
        html = _desk_html()
        # W6-e(2026-09-05): 상황판 본문과 수급 블록 사이에 내부지표 블록이 들어왔다. 이 락의 뜻은
        # "상황판이 **같은** 수급 렌더러를 쓴다"이지 "본문 바로 뒤"가 아니므로 호출만 대조한다.
        board = _js_function_body(html, "krBoardCard")
        assert "krFlowBlock(s)" in board and "krBreadthInternalsBlock(mc)" in board
        brief = _js_function_body(html, "briefFactValue")
        assert "krFlowRowsHtml(v)" in brief and "KR_FLOW_BASIS_NOTE" in brief
        assert "market_flows:'시장 수급 (일별·확정)'" in html

    def test_missing_flow_shows_the_reason_not_an_empty_panel(self):
        body = _js_function_body(_desk_html(), "krFlowBlock")
        assert "mf.blank_reason" in body and "mf.status" in body
        assert "KR_FLOW_BASIS_NOTE" in body

    def test_flow_block_renders_the_fields_the_producer_actually_emits(self, tmp_path):
        """생산자 계약(``build_market_flows_section``)의 실제 키로 렌더러를 돌린다.

        읽는 키가 실제로 생산되는지를 문자열 검사로는 알 수 없다 — 같은 payload 모양을 node 에서
        통과시켜 as-of 거래일·집계 기준이 화면 문자열에 실제로 실리는지 본다."""
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 수급 렌더러 런타임 검증 미실행(거짓 통과 방지 skip)")

        html = _desk_html()
        pieces = [
            re.search(r"var KR_FLOW_STATE_KO=\{.*?\};", html, re.S).group(0),
            re.search(r"var KR_FLOW_BASIS_NOTE=.*?;\n", html, re.S).group(0),
            _js_function_src(html, "krFlowRowsHtml"),
            _js_function_src(html, "krFlowBlock"),
        ]
        stubs = """
function esc(s){ return String(s==null?'':s); }
function fmtDec(v,d,o){ o=o||{}; var n=Number(v); return (o.signed&&n>0?'+':'')+n.toFixed(d); }
"""
        case = """
var valid={status:'VALID', rows:[
  {board:'KOSPI', state:'foreign_distrib', flow_asof_session:'2026-08-14', source:'kis',
   foreign_net_z20:-1.83, inst_net_z20:0.4, foreign_cum5_krw:-12345, foreign_cum20_krw:-98765},
  {board:'KOSDAQ', state:'neutral', flow_asof_session:'2026-08-14', source:'kis',
   foreign_net_z20:0.12, inst_net_z20:null, foreign_cum5_krw:1, foreign_cum20_krw:2}],
  as_of:'2026-08-14'};
var unsupported={status:'UNSUPPORTED', rows:[],
  blank_reason:'투자자 수급 provider 또는 board별 실제 as-of 거래일이 없어 현재 수급으로 표시할 수 없음.'};
JSON.stringify({ok:krFlowBlock({market_flows:valid}), blank:krFlowBlock({market_flows:unsupported}),
                missing:krFlowBlock({})});
"""
        src = tmp_path / "desk_flow_case.js"
        src.write_text("\n".join(pieces) + stubs + case, encoding="utf-8")
        driver = tmp_path / "run_flow_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const res=vm.runInNewContext(fs.readFileSync(process.argv[2],'utf8'), "
            "vm.createContext({}), {filename:'desk_flow.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"수급 렌더러 실행 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        ok = out["ok"]
        assert "KOSPI" in ok and "외국인 순매도 우위" in ok and "KOSDAQ" in ok and "중립" in ok
        assert "기준 2026-08-14" in ok                     # as-of 거래일
        assert "z -1.83" in ok                             # 무차원 z(금액 아님)
        assert "FHPTJ04040000" in ok and "일별·확정" in ok  # 집계 기준
        assert "12345" not in ok and "98765" not in ok      # 주식수를 원처럼 내지 않는다
        assert "표시할 수 없음" in out["blank"] and "FHPTJ04040000" in out["blank"]
        assert "status 미상" in out["missing"]              # 섹션 자체 부재도 사유로 표시


class TestDeskCompositionAdviceRender:
    """DK-5 구성 조언 카드 런타임 검증 — **reader 가 실제로 낸 payload** 를 node 에서 렌더한다.

    문자열 검사(위 TestDeskSurface)는 "읽는 키를 적었나"만 본다. 여기서는 생산자 산출을 그대로
    먹여 값·권한 라벨·빈 경로가 화면 문자열로 실제 나오는지 본다(§3-O ②: 읽는 키가 실제로
    생산되는지를 뮤테이션 없이 확인하는 계약 테스트).
    """

    def _screen_index(self, ranked: bool):
        """스크린 색인 — ``ranked`` 면 근거 축까지 채운 실제 모양(순위·family percentile·업종)."""
        from stockbot.surface.dashboard.portfolio_reader import (
            SCREEN_RANKED,
            _ScreenFacts,
            _ScreenIndex,
        )

        if not ranked:
            return _ScreenIndex("UNAVAILABLE", error="스냅샷 없음")
        symbols = (("035420", "서비스", 91.0), ("051910", "화학", 84.5))
        return _ScreenIndex(
            SCREEN_RANKED,
            ranks={symbol: (i + 1, score) for i, (symbol, _s, score) in enumerate(symbols)},
            facts={
                symbol: _ScreenFacts(
                    name=f"종목{symbol}", sector=sector, sector_code=sector,
                    percentile_basis="SECTOR", sector_group_size=30,
                    value_pctl=score, quality_pctl=score - 5.0, momentum_pctl=score - 10.0,
                    flags=(),
                )
                for symbol, sector, score in symbols
            },
            total=len(symbols),
            trading_date="2026-08-14",
        )

    def _payload(self, *, held: bool, targets: bool, sector: bool, ranked: bool = False) -> dict:
        from stockbot.surface.dashboard.portfolio_reader import _composition_advice

        rows = [
            {"symbol": "005930", "name": "삼성전자", "market_value_krw": 1_100_000.0,
             "weight_pct": 11.0, "invested_weight_pct": 56.4, "price_basis": "MARK",
             "quantity": 10, "price_krw": 110_000.0, "strategy_id": None},
            {"symbol": "000660", "name": "SK하이닉스", "market_value_krw": 850_000.0,
             "weight_pct": 8.5, "invested_weight_pct": 43.6, "price_basis": "MARK",
             "quantity": 10, "price_krw": 85_000.0, "strategy_id": None},
        ] if held else []
        concentration = {
            "rows": rows, "hhi": 0.508 if held else None,
            "effective_positions": 1.97 if held else None,
            "equity_krw": 10_000_000.0,
            "blank_reason": None if held else "보유 포지션 0건.",
        }
        target_block = {
            "rows": [
                {"symbol": "005930", "name": "삼성전자", "target_weight_frac": 0.10},
                {"symbol": "000660", "name": "SK하이닉스", "target_weight_frac": 0.02},
            ] if targets else [],
            "blank_reason": None if targets else "포트폴리오 목표가 아직 없습니다.",
        }
        snapshot = {"company_analysis": {"items": [
            {"symbol": "005930", "quick": {"identity": {"sector": "전기전자"}}},
        ]}} if sector else {}
        return _composition_advice(
            concentration, target_block, snapshot, self._screen_index(ranked),
        )

    def test_card_renders_the_reader_payload_in_node_vm(self, tmp_path):
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 구성 조언 카드 런타임 검증 미실행(거짓 통과 방지 skip)")

        html = _desk_html()
        pieces = [
            _js_function_src(html, name) for name in (
                "esc", "fmtDec", "fmtPct", "fmtFracPct", "fmtWeightPct", "fmtRatio",
                "fmtNum", "fmtScore", "fmtPctl", "cardT", "blankBlock", "csBar",
                "pfDriftPp", "pfCompRow", "pfCompConstraints", "pfCompSectors",
                "pfCompEqualWeight", "pfEvAxisText", "pfEvidenceLine", "pfSlateSectorText",
                "pfSlateRow", "pfCompScreen", "pfCompEvidence", "pfCompositionCard",
            )
        ] + [
            _js_var_src(html, name) for name in ("PF_EV_AXIS_KO", "PF_EV_SOURCE_KO")
        ]
        case = (
            "JSON.stringify({"
            "full:pfCompositionCard({composition_advice:PAYLOAD_FULL}),"
            "blank:pfCompositionCard({composition_advice:PAYLOAD_BLANK}),"
            "slate:pfCompositionCard({composition_advice:PAYLOAD_SLATE}),"
            "missing:pfCompositionCard({})});"
        )
        src = tmp_path / "desk_composition_case.js"
        src.write_text(
            "\n".join(pieces)
            + "\nvar PAYLOAD_FULL=" + json.dumps(
                self._payload(held=True, targets=True, sector=True), ensure_ascii=False
            ) + ";\n"
            + "var PAYLOAD_BLANK=" + json.dumps(
                self._payload(held=False, targets=False, sector=False), ensure_ascii=False
            ) + ";\n"
            # 근거 축이 붙은 후보 슬레이트도 **같은 카드**가 그대로 렌더한다(additive 키 무해 증명).
            + "var PAYLOAD_SLATE=" + json.dumps(
                self._payload(held=True, targets=True, sector=True, ranked=True),
                ensure_ascii=False,
            ) + ";\n" + case,
            encoding="utf-8",
        )
        driver = tmp_path / "run_composition_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const res=vm.runInNewContext(fs.readFileSync(process.argv[2],'utf8'), "
            "vm.createContext({}), {filename:'desk_composition.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"구성 조언 카드 실행 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        full = out["full"]
        assert "ADVISORY_ONLY" in full and "사람이 합니다" in full
        assert "구성 조언" in full
        # 제약 관측: 11% = 캡 초과 · 8.5% = 근접 · 5% 초과 합 19.50%.
        assert "11.00%" in full and "캡 초과" in full
        assert "8.50%" in full and "캡 근접" in full
        assert "+1.00%p" in full            # 캡 대비 초과폭
        assert "19.50%" in full             # UCITS 관측 합
        assert "0.508" in full and "1.97" in full   # HHI · 유효 종목수
        # 섹터: 알려진 1건 + 미상 1건은 사유로 남는다(추정 금지).
        assert "전기전자" in full and "섹터 미상 1종목" in full
        assert "관례" in full and "근거가 아닙니다" in full
        # 등가중: 예산 12% ÷ 2 = 6% → +4.00%p / -4.00%p.
        assert "6.00%" in full and "+4.00%p" in full and "-4.00%p" in full
        # 스크린 스냅샷 부재는 접지 않고 사유로 말한다.
        assert "스냅샷 없음" in full
        # 기대수익 추정 금지 각인이 화면까지 관통한다.
        assert "1/N" in full

        assert "구성 조언 없음" in out["blank"] and "편입 후 산출" in out["blank"]
        assert "ADVISORY_ONLY" in out["blank"]
        # 섹션 자체가 없어도 카드가 사라지지 않는다(빈 화면 금지).
        assert "구성 조언 없음" in out["missing"] and "ADVISORY_ONLY" in out["missing"]

        # 근거 축이 붙은 슬레이트는 등수 칩이 아니라 **근거 축·섹터·기보유**를 그린다(B-e 소비).
        slate = out["slate"]
        assert "종목035420" in slate and "종목051910" in slate
        assert "2026-08-14 스크린 상위" in slate and "매수 신호가 아닙니다" in slate
        # 1층 percentile 은 등수 단위로 표기(수익률 오독 금지) · 출처 라벨 병기.
        assert "밸류 91p" in slate and "1층" in slate
        assert "서비스" in slate and "화학" in slate
        # 보유 축도 같은 근거 표를 갖는다(후보만 근거 있는 비대칭 금지).
        assert "선별 근거" in slate and "매도 신호가 아닙니다" in slate


# ── DK-4 슬라이스 4: 고정헤더 목록 표 · 게이지 금지 · 계획 좌표 색축 ────────────────
# 이 세 건은 "이미 그렇게 돼 있다"가 답인 항목이 섞여 있다(전수 스캔으로 확인). 확인만 하고
# 지나가면 다음 편집이 조용히 되돌린다 — 그래서 사실이 아니라 **불변식**으로 잠근다.


def _css_rule_body(html: str, selector_line: str) -> str:
    """``\\n  <selector>{ ... }`` 규칙 1개의 본문. 선택자를 줄머리까지 앵커해
    같은 이름을 포함하는 하위 override(예: ``.pf-row > .card .tbl-wrap``)와 섞이지 않게 한다."""
    m = re.search(r"\n  " + re.escape(selector_line) + r"\{([^}]*)\}", html)
    assert m, f"desk.html 에 CSS 규칙 {selector_line!r} 이 없다 — 선택자가 바뀌었는지 확인"
    return m.group(1)


class TestDeskListTablesKeepHeadersPinned:
    """DK-4⑥ 앞단 — 스크리너·관심종목은 '고정헤더 테이블'이어야 한다(카드 그리드 금지).

    슬라이스 1이 ``.tbl-wrap`` 한 자리에 세로 상한을 주고 ``thead th`` 를 sticky 로 바꾸면서
    두 화면은 이미 요건을 충족한 상태였다(2026-08-17 전수 확인: 표 55개 전부 래퍼 안).
    남은 위험은 '충족했다'가 아니라 '앞으로 깨진다'다 — 새 표를 래퍼 없이 붙이거나
    상한/ sticky 선언을 지우면 헤더가 조용히 사라진다. 아래가 그 회귀를 실패로 만든다."""

    def test_pinned_header_pattern_exists_as_one_rule_pair(self):
        html = _desk_html()
        wrap = _css_rule_body(html, ".tbl-wrap")
        # 세로 상한이 없으면 래퍼가 세로로 스크롤될 여지가 없어 sticky 선언이 무효가 된다.
        assert "max-height:calc(" in wrap, f".tbl-wrap 세로 상한이 사라졌다: {wrap}"
        assert "overflow-x:auto" in wrap, wrap

        head = _css_rule_body(html, "thead th")
        assert "position:sticky" in head and "top:0" in head, head
        # 투명 헤더는 스크롤된 행이 비쳐 읽을 수 없게 된다.
        assert "background:var(" in head, head
        # border-collapse 표는 경계선을 셀이 아니라 표가 그려서 sticky 상태에서 함께 붙지 않는다.
        assert "box-shadow:inset" in head, head

    def test_every_desk_table_sits_inside_the_pinned_wrapper(self):
        """클래스 잠금(§3-K) — 지목된 2개만이 아니라 desk 의 모든 표가 같은 래퍼를 쓴다.

        래퍼 밖 표는 헤더 고정도, 가로 스크롤도, 테두리도 못 받는다."""
        html = _desk_html()
        total = len(re.findall(r"<table", html))
        wrapped = len(re.findall(r'class="tbl-wrap"[^<>]*><table', html))
        assert total > 0
        assert wrapped == total, (
            f"{total - wrapped}개 표가 .tbl-wrap 밖에 있다 — 헤더 고정이 그 표에서만 죽는다"
        )

    def test_screener_and_watchlist_render_rows_as_a_table_not_a_card_grid(self):
        html = _desk_html()
        for name in ("csCard", "renderWatch"):
            body = _js_function_body(html, name)
            assert 'class="tbl-wrap"><table' in body, f"{name} 표가 고정헤더 래퍼 밖이다"
            assert "<thead>" in body and "<tr" in body and "<td" in body, (
                f"{name} 이 목록을 표가 아닌 다른 형태로 그린다(카드 그리드 금지)"
            )
        # 9열 밀집 표는 좁은 부모에서 열을 찌그러뜨리지 않고 래퍼가 가로 스크롤을 맡는다.
        assert 'class="tbl-wrap"><table class="dense"' in _js_function_body(html, "csCard")

    def test_paired_row_cards_no_longer_own_a_second_scroll_that_kills_pinning(self):
        """구 결함: ``.pf-row > .card`` 가 본문 스크롤을 소유해 그 카드 안 표의 헤더 고정이 죽었다
        (그래서 긴 스크리너 표를 짝 줄에 넣지 못한다는 배치 제약이 생겼다).

        W13 C1 은 원인을 없앴다 — 짝 줄 카드는 고정 높이도 내부 스크롤도 갖지 않으므로
        ``.tbl-wrap`` 이 어느 자리에서나 자기 상한을 갖고 thead sticky 가 산다. 아래는 그 제거의
        회귀 잠금이다(스크롤 두 겹·상한 해제 예외가 되살아나면 red)."""
        html = _desk_html()
        for revived in (
            ".pf-row > .card .tbl-wrap",
            ".pf-row > .card > :not(.ph)",
            ".pf-row > .card .blank",
        ):
            assert revived not in html, f"카드 내부 스크롤 규칙이 되살아났다: {revived}"
        assert ".tbl-wrap{overflow-x:auto; max-height:calc(100vh - 200px)" in html
        body = _js_function_body(html, "renderPortfolio")
        assert 'class="pf-row"' in body and "csCard(_CS)" in body


class TestDeskHasNoGaugeRenderings:
    """DK-4⑥ 뒷단 — 게이지·도넛·원형 프로그레스 금지(owner 표시 규약).

    관례는 '숫자 + 수평 막대'다(``csBar``·``.regime .rbar``·공포탐욕 스트립). 원형 표시는
    같은 픽셀로 더 적은 정보를 주고 축이 없어 값을 못 읽힌다. 2026-08-17 전수 스캔 결과
    렌더링 0건 — 아래는 그 0 을 유지시키는 잠금이다."""

    def test_no_circular_gauge_primitive_is_used(self):
        html = _desk_html()
        for token in ("conic-gradient", "<circle", "<ellipse", "<meter", "<progress",
                      "doughnut", "radial-progress"):
            assert token not in html, f"게이지·도넛 프리미티브 {token!r} 가 desk 에 들어왔다"

    def test_canvas_arcs_are_only_full_circle_point_markers(self):
        """부분 호(arc)는 게이지 바늘·링의 서명이다. 데이터 점 마커는 항상 완전한 원.

        인자에 ``px(i)`` 처럼 중첩 괄호가 들어오므로 정규식이 아니라 깊이 계수로 잘라낸다."""
        html = _desk_html()
        arcs = []
        for m in re.finditer(r"\.arc\(", html):
            depth, i = 1, m.end()
            while depth and i < len(html):
                depth += {"(": 1, ")": -1}.get(html[i], 0)
                i += 1
            arcs.append(html[m.end() : i - 1])
        assert arcs, "arc 호출을 못 찾았다 — 셀렉터가 낡았는지 확인(0 이면 이 잠금이 무의미)"
        for args in arcs:
            tail = args.replace(" ", "").split(",")[-2:]
            assert tail == ["0", "Math.PI*2"], f"부분 호 발견(게이지 의심): .arc({args})"

    def test_fear_greed_uses_a_horizontal_scale_not_a_dial(self):
        """이름만 '게이지'인 자리 — 실제 렌더는 숫자 + 수평 그라디언트 축 + 위치 마커다."""
        body = _js_function_body(_desk_html(), "nightMarketCard")
        assert "linear-gradient(90deg" in body, "공포·탐욕 축이 수평 막대가 아니다"
        assert "conic-gradient" not in body and "rotate(" not in body


class TestDeskPlanCoordinatesUsePlanColorAxis:
    """DK-4③ 색 3축 분리의 잔여 — 계획 좌표(진입·손절·목표)는 ``--plan-*`` 만 쓴다.

    ``--err`` 는 등락/손익 축과 같은 계열의 빨강이고 ``--ok`` 는 시스템 정상 초록이다.
    손절을 ``--err`` 로, 목표를 ``--ok`` 로 그리면 한 화면에서 같은 색이 '손실'과 '손절선',
    '정상'과 '목표가'를 동시에 뜻해 문법이 무너진다. 손익 값(-2.3%)은 계속 ``--err`` 가 맞다 —
    잠그는 것은 **계획 좌표**뿐이다."""

    def test_plan_tokens_exist_in_both_themes(self):
        html = _desk_html()
        dark = html.split(":root {", 1)[1].split("color-scheme: dark;", 1)[0]
        light = html.split(':root[data-theme="light"]{', 1)[1].split("color-scheme: light;}", 1)[0]
        for token in ("--plan-entry:", "--plan-stop:", "--plan-target:"):
            assert token in dark, f"다크 테마에 {token} 이 없다"
            assert token in light, f"라이트 테마에 {token} 이 없다 — 라이트에서 색이 상속된다"

    def test_scenario_card_coordinates_use_the_plan_axis(self):
        body = _js_function_body(_desk_html(), "scenarioCards")
        assert "color:var(--plan-stop)" in body and "color:var(--plan-target)" in body
        # 시나리오 카드에는 손익·상태 값이 없다 — 등락/상태 축이 들어올 자리가 아니다.
        assert "var(--err)" not in body and "var(--ok)" not in body, body

    def test_manual_review_plan_chips_use_the_plan_axis(self):
        body = _js_function_body(_desk_html(), "renderManualBody")
        assert 'color:var(--plan-stop)">손절' in body
        assert 'color:var(--plan-target)">목표' in body

    def test_no_surface_paints_a_plan_coordinate_with_the_pnl_or_state_axis(self):
        """클래스 잠금 — 지목된 2곳이 아니라 desk 가 쓰는 두 마크업 형태 전부에 적용한다.

        ①칩/태그형: ``style="color:var(X)">손절`` (색이 라벨 앞)
        ②좌표 격자형: ``>손절</div><div class="v" style="color:var(X)">`` (색이 라벨 뒤)
        둘 다 X 는 ``--plan-*`` 여야 한다. 손익 값·판정 문구는 이 패턴에 걸리지 않으므로
        ``-2.3%`` 류가 ``--err`` 를 계속 쓰는 것은 막지 않는다(과교정 방지)."""
        html = _desk_html()
        labels = ("진입1", "진입2", "진입", "손절", "목표")
        allowed = ("--plan-entry", "--plan-stop", "--plan-target")

        for label in labels:
            for m in re.finditer(r'color:var\((--[a-z-]+)\)">' + re.escape(label), html):
                assert m.group(1) in allowed, (
                    f"계획 좌표 칩 '{label}' 이 계획축 밖 색 {m.group(1)} 을 쓴다"
                )
            pattern = r">" + re.escape(label) + r"</div><div class=\"v\"[^>]*color:var\((--[a-z-]+)\)"
            for m in re.finditer(pattern, html):
                assert m.group(1) in allowed, (
                    f"계획 좌표 격자 '{label}' 이 계획축 밖 색 {m.group(1)} 을 쓴다"
                )

    def test_chart_overlay_and_tables_share_the_same_plan_tokens(self):
        """표와 차트가 같은 좌표를 다른 색으로 말하면 3축 분리가 화면 단위로 깨진다."""
        html = _desk_html()
        theme = _js_function_body(html, "_theme")
        for token in ("--plan-entry", "--plan-stop", "--plan-target"):
            assert token in theme, f"_theme() 이 {token} 을 읽지 않는다"
        legend = _js_function_body(html, "chartLegendHtml")
        assert "var(--plan-stop)" in legend and "var(--plan-target)" in legend


# ── DK-1 폐회로 UI: 시나리오 평가 요청 버튼 · 결과 카드 ─────────────────────────────
# 서버측(라우트 · 워커 슬롯 · 표면 섹션)은 이미 배선돼 있었고 **화면만** 없었다. 여기서 잠그는
# 것은 "화면이 그 계약을 실제로 소비하는가" 하나다: ①버튼이 그 라우트를 부르고 ②카드가 표면
# ``scenario_evaluation_jobs`` 섹션을 읽고 ③서버 문자열이 전부 ``esc()`` 를 지나며 ④거부 코드
# 어휘가 라우트와 어긋나지 않는다. ③④는 문자열 검사로 끝내지 않고 **생산자가 실제로 만든 job
# payload** 를 node 에서 렌더해 확인한다(§3-O② 읽는 키가 실제로 생산되는가).


def _route_src(name: str) -> str:
    """``stockbot/surface/dashboard/app.py`` 의 라우트 함수 1개. 어휘 대조를 그 함수로 좁힌다."""
    src = (Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "app.py").read_text(
        encoding="utf-8",
    )
    start = src.find(f"\n    def {name}(")
    assert start >= 0, f"stockbot/surface/dashboard/app.py 에 {name} 라우트가 없다 — 이름이 바뀌었는지 확인"
    end = src.find("\n    @app.", start)
    assert end > start, f"{name} 라우트의 끝을 찾지 못했다"
    return src[start:end]


def _desk_src_between(start_marker: str, end_marker: str) -> str:
    """desk.html 원문 구간 1개(함수가 아닌 ``var`` 선언 묶음을 그대로 실행하려고 쓴다)."""
    html = _desk_html()
    a = html.find(start_marker)
    b = html.find(end_marker, a)
    assert a >= 0 and b > a, f"desk.html 에서 {start_marker!r}~{end_marker!r} 구간을 찾지 못했다"
    return html[a:b]


def _scenario_evaluation_jobs() -> list[dict]:
    """PENDING · REJECTED · SUCCEEDED 세 job 을 **생산자 계약으로** 만들어 표면 items 형상으로 낸다.

    표면 섹션의 항목은 ``ScenarioEvaluationJob.to_dict()`` 그대로다(surface_export
    ``build_scenario_evaluation_jobs_section``). 손으로 dict 를 적으면 키가 바뀌어도 테스트가
    green 이라 계약이 아니라 기대만 잠근다 — 그래서 실제 job 계약과 matcher 산출을 쓴다.
    """
    import tempfile

    from stockbot.analysis.evaluate_scenarios_jobs import (
        evaluate_scenario_job,
        submit_scenario_evaluation,
    )
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from tests.unit.test_scenario_matcher import _candidate

    analysis = {
        "symbol": "005930", "market": "KR", "analysis_id": "analysis-1",
        "revision": "analysis-rev-1", "evidence_set_id": "evidence-1",
        "quick": {
            "market_snapshot": {
                "bar_revision": "krx:005930:2026-07-29",
                "price_as_of": "2026-07-30T00:30:00+00:00",
            },
            "section_health": [["price_bars", "LIVE"]],
        },
    }
    candidate = _candidate(
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0, support_zone_count=2,
            resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )
    evidence = candidate.candidate_evidence
    assert evidence is not None
    common = {
        "actor": "desk", "symbol": "005930", "analysis_id": "analysis-1",
        "analysis_revision": "analysis-rev-1", "evidence_set_id": "evidence-1",
        "bar_revision": "krx:005930:2026-07-29",
    }
    with tempfile.TemporaryDirectory() as tmp:
        pending = submit_scenario_evaluation(
            tmp, requested_at="2026-07-30T01:00:00+00:00",
            request_id="evaluate-desk-pending", **common,
        )
        rejected = evaluate_scenario_job(
            tmp,
            request_id=submit_scenario_evaluation(
                tmp, requested_at="2026-07-30T02:00:00+00:00",
                request_id="evaluate-desk-rejected", **common,
            ).request_id,
            analysis=analysis, candidate=None, expires_at="2026-07-31T00:00:00+00:00",
            strategy_revision="git:test", completed_at="2026-07-30T02:01:00+00:00",
        )
        succeeded = evaluate_scenario_job(
            tmp,
            request_id=submit_scenario_evaluation(
                tmp, requested_at="2026-07-30T03:00:00+00:00",
                request_id="evaluate-desk-succeeded", candidate_id=evidence.candidate_id,
                scan_run_id=evidence.scan_run_id, **common,
            ).request_id,
            analysis=analysis, candidate=candidate, expires_at="2026-07-31T00:00:00+00:00",
            strategy_revision="git:test", completed_at="2026-07-30T03:01:00+00:00",
        )
    return [job.to_dict() for job in (pending, rejected, succeeded)]


class TestDeskScenarioEvaluationClosedLoop:
    """DK-1 잔여: ``EVALUATE_SCENARIOS`` 요청 버튼과 판정 결과 카드의 화면 배선."""

    def test_analysis_view_wires_the_button_card_and_snapshot_refresh(self):
        html = _desk_html()
        opened = _js_own_body(html, "openAnalysis")

        # 버튼은 분석 화면 액션 줄, 카드는 오른쪽 열의 전용 자리(스냅샷 갱신 때 이 자리만 다시 그린다).
        assert "scnEvalButtonHtml(code, an)" in opened
        assert '<div id="scnEvalHost">' in opened and "scenarioEvaluationCard(code)" in opened
        # 버튼 → 라우트. 경로·메서드·시장이 실제로 실린다.
        request = _js_function_body(html, "requestScenarioEvaluation")
        assert "'/api/stock/evaluate_scenarios'" in request
        assert "method:'POST'" in request and "marketOf(code)" in request
        assert 'onclick="requestScenarioEvaluation(' in _js_function_body(html, "scnEvalButtonHtml")
        # 카드 → 표면 섹션(생산자 섹션 이름을 그대로 읽는다).
        assert "scenario_evaluation_jobs" in _js_function_body(html, "scnEvalJobsFor")
        # 판정은 최대 6분 뒤에 온다 — 15초 페이지 폴링이 이 자리를 다시 그려야 폐회로가 닫힌다.
        assert "scnEvalRefresh(_curAnalysisCode)" in _js_function_body(html, "renderAll")
        assert "flashSet('scnEvalHost'" in _js_function_body(html, "scnEvalRefresh")

    def test_failure_paths_are_shown_not_swallowed(self):
        request = _js_function_body(_desk_html(), "requestScenarioEvaluation")

        # 실패를 조용히 삼키지 않는다: 응답 실패·네트워크 실패 둘 다 사유를 남긴다.
        assert "scnEvalErrorText(d, x.st)" in request
        assert "'평가 요청 실패(네트워크)'" in request
        assert "catch(function(){" in request
        # 낙관적 렌더 금지 — 판정·영속은 서버·워커 소관이라 스냅샷을 다시 읽는다.
        assert "setTimeout(refreshSnap" in request

    def test_rejection_vocabulary_matches_the_route_contract(self):
        """화면의 폐쇄형 한글 사유가 라우트 ``error_code`` 어휘와 어긋나면 사용자는 원인을 못 읽는다."""
        html = _desk_html()
        codes = set(re.findall(r'"error_code": "([A-Z_]+)"', _route_src("stock_evaluate_scenarios")))
        assert codes, "라우트에서 error_code 를 찾지 못했다 — 계약 표기가 바뀌었는지 확인"

        vocab = _desk_src_between("var SCN_EVAL_ERROR_KO={", "var SCN_EVAL_STATUS_KO=")
        for code in sorted(codes):
            assert code in vocab, f"desk 가 거부 코드 {code} 의 한글 사유를 갖고 있지 않다"
        # 매핑에 없는 코드도 숨기지 않는다(서버 원문 + HTTP 상태를 그대로 낸다).
        error_text = _js_function_body(html, "scnEvalErrorText")
        assert "SCN_EVAL_ERROR_KO[code]" in error_text
        assert "d.error" in error_text and "HTTP " in error_text
        # 표기 SSOT: 새 숫자도 포맷터를 지난다(toFixed 직행 금지 — DK-4 슬라이스 2 계약).
        for name in ("scenarioEvaluationCard", "scnEvalOutcomeHtml", "scnEvalButtonHtml"):
            assert "toFixed(" not in _js_function_body(html, name), name

    def test_card_renders_real_durable_jobs_in_node_vm(self, tmp_path):
        """생산자가 만든 job payload 를 그대로 렌더한다 — 값·한글 병기·빈 경로·XSS 를 실행으로 본다."""
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 시나리오 평가 카드 런타임 검증 미실행(거짓 통과 방지 skip)")

        html = _desk_html()
        pending, rejected, succeeded = _scenario_evaluation_jobs()
        assert (pending["status"], rejected["status"], succeeded["status"]) == (
            "PENDING", "REJECTED", "SUCCEEDED",
        )
        outcomes = succeeded["match_set"]["outcomes"]
        supported = [row for row in outcomes if row["status"] == "SUPPORTED"]
        assert supported, "matcher 산출에 SUPPORTED 가 없다 — fixture 가 좌표 경로를 안 태운다"
        # 서버가 낸 문자열에 마크업이 섞여도 화면이 그것을 실행하지 않아야 한다.
        rejected = dict(rejected, detail="<script>alert(1)</script> & 근거 없음")

        pieces = [_desk_src_between("var _scnEvalBusy={}", "function scnEvalToken(")]
        pieces += [
            _js_function_src(html, name) for name in (
                "esc", "fmtDec", "fmtPct", "fmtRatio", "fmtNum", "fmtPx", "fmtAgo",
                "timeValue", "zonedParts", "fmtKstStamp", "cardT",
                "scnEvalToken", "scnEvalTokens", "scnEvalJobsFor", "scnEvalCandidatePin",
                "scnEvalOutcomeHtml", "scenarioEvaluationCard", "scnEvalButtonHtml",
                "scnEvalErrorText",
            )
        ]
        stubs = (
            "var _curAnalysisCode=null;\n"
            "var MARKETS={AAPL:'US'};\n"
            "function prettyToken(t){ return String(t||'').replace(/_/g,' '); }\n"
            "function marketOf(code){ return MARKETS[code]||'KR'; }\n"
            "function findCandidate(code){ var it=((SNAP.candidates||{}).items)||[];\n"
            "  for(var i=0;i<it.length;i++){ if(it[i].symbol===code) return it[i]; } return null; }\n"
        )
        case = (
            "SNAP={scenario_evaluation_jobs:{items:JOBS}, candidates:{items:[{symbol:'005930',"
            "candidate_id:'scan-1:005930', scan_run_id:'scan-1', evidence_status:'VALID'},"
            "{symbol:'AAPL', candidate_id:'us-1:AAPL', scan_run_id:'us-1', evidence_status:'VALID'},"
            "{symbol:'000660', candidate_id:'scan-1:000660', scan_run_id:'scan-1',"
            " evidence_status:'STALE'}]}};\n"
            "var out={};\n"
            "out.otherSymbol=scenarioEvaluationCard('000660');\n"
            "var usTwin=JSON.parse(JSON.stringify(JOBS[0]));\n"
            "usTwin.market='US'; usTwin.request_id='evaluate-desk-us-twin';\n"
            "SNAP.scenario_evaluation_jobs.items=[usTwin];\n"
            "out.usTwinOnKrScreen=scenarioEvaluationCard('005930');\n"
            "out.pinUs=JSON.stringify(scnEvalCandidatePin('AAPL'));\n"
            "out.pinStaleEvidence=JSON.stringify(scnEvalCandidatePin('000660'));\n"
            "SNAP.scenario_evaluation_jobs.items=[JOBS[0]];\n"
            "out.pending=scenarioEvaluationCard('005930');\n"
            "SNAP.scenario_evaluation_jobs.items=[JOBS[1]];\n"
            "out.rejected=scenarioEvaluationCard('005930');\n"
            "SNAP.scenario_evaluation_jobs.items=[JOBS[2]];\n"
            "out.succeeded=scenarioEvaluationCard('005930');\n"
            "SNAP.scenario_evaluation_jobs.items=JOBS;\n"
            "out.latest=scenarioEvaluationCard('005930');\n"
            "SNAP.scenario_evaluation_jobs={items:[JOBS[0]], errors:[{file:'evaluate-desk-x.json',"
            "error:'corrupt scenario evaluation job'}]};\n"
            "out.damaged=scenarioEvaluationCard('005930');\n"
            "SNAP.scenario_evaluation_jobs.items=[];\n"
            "out.empty=scenarioEvaluationCard('005930');\n"
            "SNAP.scenario_evaluation_jobs={};\n"
            "out.sectionMissing=scenarioEvaluationCard('005930');\n"
            "out.pin=JSON.stringify(scnEvalCandidatePin('005930'));\n"
            "out.button=scnEvalButtonHtml('005930',{analysis_id:'analysis-1'});\n"
            "out.buttonNoAnalysis=scnEvalButtonHtml('005930',null);\n"
            "out.errorKnown=scnEvalErrorText({error_code:'ANALYSIS_REQUIRED',error:'raw'},400);\n"
            "out.errorUnknown=scnEvalErrorText({error_code:'NEW_CODE',error:'서버 원문'},500);\n"
            "JSON.stringify(out);\n"
        )
        src = tmp_path / "desk_scenario_evaluation_case.js"
        src.write_text(
            "\n".join(pieces) + "\n" + stubs
            + "var JOBS=" + json.dumps([pending, rejected, succeeded], ensure_ascii=False) + ";\n"
            + case,
            encoding="utf-8",
        )
        driver = tmp_path / "run_scenario_evaluation_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const res=vm.runInNewContext(fs.readFileSync(process.argv[2],'utf8'), "
            "vm.createContext({}), {filename:'desk_scenario_evaluation.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"시나리오 평가 카드 실행 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        # ① 요청이 없으면 아무것도 그리지 않는다(빈 카드·"없음" 라벨 금지). 섹션에 손상 파일이
        #    있어도 요청 없는 종목에 카드를 만들어 내지 않는다.
        assert out["empty"] == "" and out["sectionMissing"] == "" and out["otherSymbol"] == ""
        # ①-b 손상된 sibling job 은 items 에서 빠진다 — 그 결번을 카드가 조용히 넘기지 않는다.
        assert "판독 불가 평가 요청 1건" in out["damaged"]
        assert "판독 불가" not in out["pending"]
        # ② 대기 상태를 정직하게 말한다(워커 주기를 숨기지 않는다).
        assert "PENDING" in out["pending"] and "판정 대기" in out["pending"]
        assert "5분" in out["pending"] and "60초" in out["pending"]
        assert "evaluate-desk-pending" in out["pending"]
        # ③ 기각 = 결손 근거를 한글 병기로(원문 토큰 보존).
        assert "REJECTED" in out["rejected"] and "근거 부족으로 기각" in out["rejected"]
        for token, korean in (
            ("candidate_evidence", "스캔 후보 근거 없음"),
            ("allowed_playbooks", "허용 플레이북 없음"),
            ("key_levels", "핵심 레벨 없음"),
        ):
            assert f"{korean}({token})" in out["rejected"], token
        # ④ XSS: 서버 문자열은 esc() 를 지나 텍스트로만 남는다.
        assert "<script>alert(1)</script>" not in out["rejected"]
        assert "&lt;script&gt;alert(1)&lt;/script&gt; &amp; 근거 없음" in out["rejected"]
        # ⑤ 판정 성공 = 플레이북별 SUPPORTED/REJECTED 와 좌표(포맷터 통과·계획축 색).
        assert "SUCCEEDED" in out["succeeded"] and "SUPPORTED · 지지" in out["succeeded"]
        assert (
            f"플레이북 {len(outcomes)}건 중 지지 {len(supported)}건" in out["succeeded"]
        )
        for row in supported:
            assert f'color:var(--plan-entry)">{row["entry"]:,.0f}' in out["succeeded"]
            assert f'color:var(--plan-stop)">{row["stop"]:,.0f}' in out["succeeded"]
        # 목표·R:R 이 없는 플레이북은 0 으로 강등하지 않고 dash 로 남는다(§D 데이터 정직성).
        assert any(row["target"] is None for row in supported)
        assert 'color:var(--plan-target)">—' in out["succeeded"]
        assert "scan-1:005930" in out["succeeded"]   # 화면이 pin 한 후보 근거를 그대로 표시
        # ⑥ 매수 신호가 아니라는 계약을 화면이 말한다.
        assert "매수 신호가 아니며" in out["succeeded"]
        # ⑦ 여러 요청이 있으면 최신 1건 + 총 건수(과거 요청을 조용히 지우지 않는다).
        assert "이 종목 요청 3건" in out["latest"] and "evaluate-desk-succeeded" in out["latest"]
        # ⑧ 후보 근거 pin 은 화면이 보고 있는 그 후보에서만 나온다. 미장 후보(서버 400)와 근거가
        #    VALID 가 아닌 후보는 싣지 않는다 — 영구 REJECTED 가 될 요청을 만들지 않는다.
        assert json.loads(out["pin"]) == {
            "candidate_id": "scan-1:005930", "scan_run_id": "scan-1",
        }
        assert json.loads(out["pinUs"]) is None
        assert json.loads(out["pinStaleEvidence"]) is None
        # ⑧-b 같은 티커의 다른 시장 판정을 이 종목 카드에 붙이지 않는다.
        assert out["usTwinOnKrScreen"] == ""
        # ⑨ 분석 정본이 없으면 누르면 반드시 실패할 버튼을 활성으로 두지 않는다.
        assert "onclick=\"requestScenarioEvaluation('005930')\"" in out["button"]
        assert "disabled" in out["buttonNoAnalysis"] and "저장 분석 정본" in out["buttonNoAnalysis"]
        # ⑩ 거부 사유는 한글, 미등록 코드는 서버 원문 그대로.
        assert "저장 분석이 없습니다" in out["errorKnown"] and "400" in out["errorKnown"]
        assert "NEW_CODE" in out["errorUnknown"] and "서버 원문" in out["errorUnknown"]


# ── DK-7 휴장일 표식 — 브리핑 카드가 생산자 2키를 화면 사실로 옮긴다 ─────────────────
def _brief_sections(tmp_path, monkeypatch) -> tuple[dict, dict]:
    """``build_market_briefs_section`` **생산자 산출 그대로** 두 섹션(휴장 세션 · 정상 세션).

    손으로 dict 를 적으면 생산자가 키를 바꿔도 화면 테스트가 green 이라 계약이 아니라 기대만
    잠근다 — 그래서 실제 원장(``MarketBriefStore``)과 실제 섹션 빌더를 태운다. 캘린더만 주입해
    실 XKRX 구성(수 초)과 달력 개정에 흔들리지 않게 한다.
    """
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from stockbot.shared.contracts.market_brief import BriefKind
    from stockbot.surface import surface_export
    from tests.unit.test_market_brief import _snapshot
    from tests.unit.test_surface_export import _FakeKrHolidayCalendar

    store = MarketBriefStore(tmp_path)
    store.append(_snapshot(), BriefKind.PREMARKET, session_date="2026-08-17")  # 휴장일 오발행
    store.append(
        _snapshot(generated="2026-08-18T02:10:00+00:00"),
        BriefKind.INTRADAY,
        session_date="2026-08-18",
    )
    monkeypatch.setattr(
        surface_export,
        "_kr_holiday_calendar_or_none",
        lambda: _FakeKrHolidayCalendar({"20260817": False, "20260818": True}),
    )
    holiday = surface_export.build_market_briefs_section(tmp_path, session_date="2026-08-17")
    trading = surface_export.build_market_briefs_section(tmp_path, session_date="2026-08-18")
    # 생산자 계약 앵커 — 화면이 읽는 그 두 키가 실제로 나온다(키 이름이 바뀌면 여기서 먼저 깨진다).
    assert holiday["non_trading_session"] is True
    assert holiday["non_trading_dates"] == ["2026-08-17"]
    assert trading["non_trading_session"] is False
    assert trading["non_trading_dates"] == ["2026-08-17"]
    return holiday, trading


class TestDeskMarksNonTradingBriefSessions:
    """2026-08-17 대체공휴일에 브리핑 4건이 오발행됐다(발행 게이트로 재발 차단 · 파일은 원장 보존).

    화면 몫은 하나다 — 그 이력이 정상 세션처럼 보이지 않게 **사실을 덧붙이는 것**. 본문을 지우거나
    접지 않는다(숨김은 해결이 아니다). 두 키는 additive 라 구 스냅샷에서는 아무 것도 그리지 않는다.
    """

    def test_card_reads_both_producer_keys_and_never_censors_the_body(self):
        html = _desk_html()
        body = _js_function_body(html, "briefReportCard")

        # 화면은 스스로 날짜를 판정하지 않는다 — 생산자 두 키만 읽는다.
        assert "mb.non_trading_session===true" in body
        assert "Array.isArray(mb.non_trading_dates)" in body, "배열 아님(구 스냅샷)을 가드해야 한다"
        # 표식은 헤더·이력 줄에만 붙는다. 본문 렌더(briefTab)는 휴장 여부를 아예 모른다 =
        # 어떤 브리핑도 숨기거나 걸러내지 않는다.
        assert "non_trading" not in _js_function_body(html, "briefTab")
        # 날짜는 반드시 esc() 를 지난다(스냅샷 문자열을 마크업으로 실행하지 않는다).
        assert "esc(d)+' '+BRIEF_NON_TRADING_HIST_KO" in body

    def test_labels_are_closed_form_and_reuse_the_health_color_axis(self):
        html = _desk_html()

        # 폐쇄형 어휘 2개 — 데이터로 문장을 합성하지 않는다.
        assert html.count("var BRIEF_NON_TRADING_KO='휴장일';") == 1
        assert html.count("var BRIEF_NON_TRADING_HIST_KO='휴장일(발행 이력)';") == 1
        # 색은 기존 health 축의 warn 그룹 하나뿐 — 새 색 문법을 만들지 않는다(DK-4 색 3축 분리).
        warn = re.search(r"\n  (\.hbadge\.STALE[^{]*)\{background:var\(--warn-soft\)", html)
        assert warn, "hbadge warn 규칙을 찾지 못했다 — 선택자가 바뀌었는지 확인"
        assert ".hbadge.NON_TRADING" in warn.group(1)
        assert html.count(".hbadge.NON_TRADING") == 1, "같은 토큰이 두 색 그룹에 들어가 있다"

    def test_card_renders_the_real_producer_section_in_node_vm(
        self, tmp_path, monkeypatch,
    ):
        """생산자 산출을 그대로 렌더한다 — 표식 · 본문 보존 · 구 스냅샷 무해 · XSS 를 실행으로 본다."""
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 휴장 표식 런타임 검증 미실행(거짓 통과 방지 skip)")

        html = _desk_html()
        holiday, trading = _brief_sections(tmp_path, monkeypatch)
        # 구 스냅샷(=두 키가 없던 시절) 형상. 값 조작이 아니라 키 부재를 그대로 만든다.
        legacy = {k: v for k, v in holiday.items() if not k.startswith("non_trading")}
        # 스냅샷 문자열에 마크업이 섞여도 화면이 그것을 실행하지 않아야 한다.
        hostile = dict(holiday, non_trading_dates=["<script>alert(1)</script>"])

        pieces = [
            _desk_src_between("// 휴장 표식 폐쇄형 어휘", "function briefReportCard("),
            _js_function_src(html, "esc"),
            _js_function_src(html, "tabId"),
            _js_function_src(html, "tabAttrs"),
            _js_function_src(html, "briefReportCard"),
        ]
        case = (
            "var _briefKind='PREMARKET';\n"
            "var out={};\n"
            "out.holiday=briefReportCard({market_briefs:HOLIDAY});\n"
            "out.trading=briefReportCard({market_briefs:TRADING});\n"
            "out.legacy=briefReportCard({market_briefs:LEGACY});\n"
            "out.hostile=briefReportCard({market_briefs:HOSTILE});\n"
            "out.sectionMissing=briefReportCard({});\n"
            "JSON.stringify(out);\n"
        )
        src = tmp_path / "desk_non_trading_case.js"
        src.write_text(
            "\n".join(pieces) + "\n"
            + "var HOLIDAY=" + json.dumps(holiday, ensure_ascii=False) + ";\n"
            + "var TRADING=" + json.dumps(trading, ensure_ascii=False) + ";\n"
            + "var LEGACY=" + json.dumps(legacy, ensure_ascii=False) + ";\n"
            + "var HOSTILE=" + json.dumps(hostile, ensure_ascii=False) + ";\n"
            + case,
            encoding="utf-8",
        )
        driver = tmp_path / "run_non_trading_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const res=vm.runInNewContext(fs.readFileSync(process.argv[2],'utf8'), "
            "vm.createContext({}), {filename:'desk_non_trading.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"휴장 표식 렌더 실행 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        badge = '<span class="hbadge NON_TRADING">휴장일</span>'
        # ① 선택 세션이 확정 휴장 → 세션 날짜 옆 헤더 표식.
        assert badge in out["holiday"]
        assert "2026-08-17" in out["holiday"]
        # ② 이력 날짜 목록 — 그 날짜에 같은 표식(정상 세션을 보고 있을 때도 이력은 계속 표식된다).
        assert '<span class="hbadge NON_TRADING">2026-08-17 휴장일(발행 이력)</span>' in out["holiday"]
        assert "이력 휴장일 발행" in out["holiday"] and "이력 휴장일 발행" in out["trading"]
        # ③ 정상 세션에는 헤더 표식이 없다(모든 날짜를 휴장으로 칠하지 않는다).
        assert badge not in out["trading"] and "2026-08-18" in out["trading"]
        # ④ 본문·건수는 그대로다 — 오발행 이력을 숨기지 않고 사실만 덧붙인다.
        assert "PRODUCED" in out["holiday"] and 'id="briefBody"' in out["holiday"]
        assert 'role="tabpanel"' in out["holiday"]
        # ⑤ 구 스냅샷(키 부재)·섹션 자체 부재에서는 아무 것도 그리지 않는다(additive 하위호환).
        assert "NON_TRADING" not in out["legacy"] and "휴장" not in out["legacy"]
        assert "NON_TRADING" not in out["sectionMissing"]
        assert 'id="briefBody"' in out["legacy"]   # 카드 자체는 그대로 산다
        # ⑥ XSS: 스냅샷 문자열은 esc() 를 지나 텍스트로만 남는다.
        assert "<script>alert(1)</script>" not in out["hostile"]
        assert "&lt;script&gt;alert(1)&lt;/script&gt; 휴장일(발행 이력)" in out["hostile"]


class TestDeskPlanReviewSection:
    """계획 준수 복기 소절(설계 2.21.8) — 화면 계약과 실제 렌더."""

    def test_section_is_wired_into_both_account_render_paths(self):
        html = _desk_html()
        account = _js_function_body(html, "renderAccount")

        # 보유 0건 분기와 보유 표 분기 **둘 다** — 한쪽만 배선하면 빈 계좌에서 소절이 사라진다.
        # W13 C3: 두 분기가 같은 조립 문자열(`below`)을 쓴다 — 사본이 둘이면 한쪽만 고쳐지는
        # 드리프트가 생기므로, 여기서는 "한 번 조립해 두 분기가 모두 쓴다"를 잠근다.
        assert account.count("renderTossPlanReview(lane)") == 1
        assert account.count("var below=") == 1
        assert account.count("below+") == 2, "빈 계좌 분기와 보유 표 분기 중 한쪽이 소절을 잃었다"
        # 체결 기록 축 아래에 붙는다(설계: 그 축 아래 소절).
        assert account.index("renderTossOrderHistory(lane)") < account.index(
            "renderTossPlanReview(lane)"
        )

    def test_closed_korean_dictionary_separates_unplanned_from_unknown(self):
        html = _desk_html()

        assert "var _PLAN_VERDICT_KO={PLANNED:'계획 내', UNPLANNED:'계획 근거 미확인'" in html
        # 설계가 지정한 문구를 그대로 쓴다.
        assert "계획 근거 미확인" in html
        # 두 판정이 같은 문구를 쓰면 "모름"이 "미계획"으로 읽힌다.
        assert "UNKNOWN:'그날 계획 산출 없음'" in html
        section = _js_function_body(html, "renderTossPlanReview")
        # 게이지 없음(수치+텍스트만) · 포맷터 SSOT 사용 · toFixed 직접 호출 없음.
        assert "gauge" not in section and "toFixed" not in section
        assert "fmtNum(" in section and "fmtFracPct(" in section
        # 임계는 화면이 다시 적지 않고 생산자 값을 쓴다(이원화 차단).
        assert "pr.thresholds" in section and "3%" not in section

    def test_section_renders_the_real_producer_payload_in_node_vm(self, tmp_path):
        """생산자 산출을 그대로 렌더한다 — 3분류 표기 · 근거 각인 · 빈 데이터 무렌더 · XSS."""
        import shutil

        node = shutil.which("node")
        if node is None:
            pytest.skip("node 부재 — 복기 소절 런타임 검증 미실행(거짓 통과 방지 skip)")

        from datetime import date

        from stockbot.analysis.trade_plan_review import build_plan_review
        from stockbot.portfolio.toss_account_ledger import (
            build_order_history_view,
            parse_toss_order,
        )
        from stockbot.shared.paths import candidates_dir
        from tests.unit.test_trade_plan_review import (
            _daily,
            _raw,
            _write_candidate_file,
        )

        observe = tmp_path / "observe"
        _write_candidate_file(
            candidates_dir(observe), market="KR", scan_mode="PREMARKET",
            trading_date="2026-08-14", symbol="005930",
            candidate_id="scan-14:005930", scan_run_id="scan-14",
        )
        _daily(observe, market="KR", symbol="005930", bars=(("2026-08-14", 70000.0, 73000.0),))
        raws = [
            _raw("planned", "005930", "BUY", price="72500", at="2026-08-14T10:00:00+09:00"),
            _raw("unplanned", "000660", "BUY", price="50000", at="2026-08-14T10:05:00+09:00"),
            _raw("unknown", "005930", "SELL", price="71000", at="2026-08-13T10:00:00+09:00"),
        ]
        view = build_order_history_view(
            [parse_toss_order(row) for row in raws], as_of=date(2026, 8, 20),
        )
        review = build_plan_review(
            view["periods"]["all"]["items"],
            state_dir=tmp_path / "state", observe_dir=observe,
            us_candidates_dir=None, as_of=date(2026, 8, 20),
        )
        assert review["counts"] == {"PLANNED": 1, "UNPLANNED": 1, "UNKNOWN": 1}
        assert review["behavior_counts"]["CHASE_BUY"] == 1

        hostile = json.loads(json.dumps(review))
        hostile["rows"][0]["verdict"] = "<script>alert(1)</script>"
        hostile["rows"][0]["candidate_id"] = "<img src=x onerror=alert(2)>"

        html = _desk_html()
        pieces = [
            "var _TOSS_PLAN_OPEN=true;",
            "function nm(code){ return code; }",
            _desk_src_between("// 계획 준수 복기 폐쇄형 사전", "var _TOSS_HISTORY_OPEN"),
            _js_function_src(html, "esc"),
            _js_function_src(html, "fmtDec"),
            _js_function_src(html, "fmtPct"),
            _js_function_src(html, "fmtFracPct"),
            _js_function_src(html, "fmtNum"),
            _js_function_src(html, "planKo"),
            _js_function_src(html, "planBehaviorTag"),
            _js_function_src(html, "planEvidenceCell"),
            _js_function_src(html, "renderTossPlanReview"),
        ]
        case = (
            "var out={};\n"
            "out.full=renderTossPlanReview({plan_review:REVIEW});\n"
            "out.hostile=renderTossPlanReview({plan_review:HOSTILE});\n"
            "out.noKey=renderTossPlanReview({});\n"
            "out.empty=renderTossPlanReview({plan_review:EMPTY});\n"
            "JSON.stringify(out);\n"
        )
        src = tmp_path / "desk_plan_review_case.js"
        src.write_text(
            "\n".join(pieces) + "\n"
            + "var REVIEW=" + json.dumps(review, ensure_ascii=False) + ";\n"
            + "var HOSTILE=" + json.dumps(hostile, ensure_ascii=False) + ";\n"
            + "var EMPTY=" + json.dumps(
                dict(review, rows=[], fill_count=0, blank_reason=None), ensure_ascii=False,
            ) + ";\n"
            + case,
            encoding="utf-8",
        )
        driver = tmp_path / "run_plan_review_vm.js"
        driver.write_text(
            "const vm=require('vm'), fs=require('fs');\n"
            "const res=vm.runInNewContext(fs.readFileSync(process.argv[2],'utf8'), "
            "vm.createContext({}), {filename:'desk_plan_review.js'});\n"
            "process.stdout.write(String(res));\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [node, str(driver), str(src)], capture_output=True, text=True, encoding="utf-8",
        )
        assert proc.returncode == 0, f"복기 소절 렌더 실행 실패:\n{proc.stderr}"
        out = json.loads(proc.stdout)

        full = out["full"]
        # ① 세 판정 문구가 모두 화면에 있고 서로 다르다.
        assert "계획 내" in full and "계획 근거 미확인" in full and "그날 계획 산출 없음" in full
        # ② PLANNED 행은 그 파일에서 읽은 실제 id 를 각인해 보여준다.
        assert "scan-14:005930" in full and "scan-14" in full
        # ③ 행동 증거는 판정 + 근거 수치를 title 로 동봉한다(성격 서술 없음).
        assert "추격매수 후보 · 해당" in full and "시가 70,000" in full
        # 집계 칸은 항상 있지만, stop 없는 건에는 행 태그를 붙이지 않는다.
        assert "손절선 이탈 후 보유</div>" in full
        assert "손절선 이탈 후 보유 · " not in full
        # ④ 데이터가 없으면 소절 자체를 그리지 않는다.
        assert out["noKey"] == "" and out["empty"] == ""
        # ⑤ XSS: 스냅샷 문자열은 esc() 를 지나 텍스트로만 남는다.
        assert "<script>alert(1)</script>" not in out["hostile"]
        assert "<img src=x onerror=alert(2)>" not in out["hostile"]
        assert "알 수 없는 상태" in out["hostile"]  # 미등록 판정값은 한글을 지어내지 않는다


class TestDeskMethodologyRoute:
    """``GET /api/desk/methodology`` — 지도 해설이 읽는 방법론 라이브 계약(판독 전용).

    해설 화면이 임계·가중을 자기 HTML 에 적으면 코드가 바뀐 순간 거짓말이 되므로, 화면은 이
    라우트만 읽는다. 여기서는 **라우트 계약**(스키마·서브트리·읽기 전용)만 본다 — 값이 1차
    출처와 같은지는 ``tests/unit/test_desk_methodology.py`` 가 잠근다.
    """

    def test_route_serves_the_versioned_contract_with_every_subtree(self, client):
        response = client.get("/api/desk/methodology")
        assert response.status_code == 200
        payload = response.json()
        assert payload["schema"] == "desk_methodology.v1"
        assert payload["generated_at_utc"]
        for section in (
            "kr_scan", "kr_entry", "kr_screen", "external_context", "selection",
            "manage_ladder", "us_scan", "us_screen", "horizon_scoring",
        ):
            assert section in payload, f"해설 소비자가 바인딩하는 키 누락: {section}"
            assert "error" not in payload[section], (
                f"{section} 조립 실패: {payload[section].get('error')}"
            )
        # 해설이 실제로 쓰는 대표 수치가 라우트를 통해 온다(HTML 하드코딩 회귀 락).
        assert payload["kr_scan"]["engines"]["total"] > 0
        assert payload["kr_entry"]["hard_blocks"]["count"] == 17   # STR-5: 누적 DD block 삭제

    def test_route_is_read_only(self, client):
        assert client.post("/api/desk/methodology").status_code == 405

    def test_route_holds_no_order_or_write_capability(self):
        src = _route_src("desk_methodology")
        for forbidden in ("write_json", "open(", "subprocess", "requests", "httpx"):
            assert forbidden not in src, f"판독 전용 라우트에 {forbidden} 이 있다"


class TestPositionNarrativeRoute:
    """DK-18 S7 D4: ``GET /api/position_narrative`` — 보유 포지션 서술 글루(재계산 0).

    이 라우트가 잠그는 계약 5가지: ①표면 보유행 + 그 행의 ``_position_detail`` + **진입 당시
    identity 가 맞는** 후보 + core 리뷰가 D1 조립기로 그대로 들어가 6섹션이 나온다 ②identity 가
    안 맞는 오늘 후보로 **대체하지 않고** 사유를 남긴다 ③보유 0·미발견·스냅샷 손상은 각각
    ``MISSING``/``NOT_FOUND``/``BROKEN`` + 사유다(빈 정상 위장 금지) ④미장 비교군 arm 은 본장부와
    lane 이 분리된다 ⑤권한은 ``ADVISORY_ONLY`` 이고 라우트에 쓰기 능력이 없다.
    """

    # ------------------------------------------------------------------ 픽스처
    def _client(self, dirs, snapshot_path, tmp_path, **over):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            equity_curve_path=tmp_path / "learning" / "equity_curve" / "counterfactual.json",
            observe_dir=tmp_path / "observe",
            **over,
        ))

    def _row(self) -> dict[str, Any]:
        """``surface_export._shadow_position_view`` 행 + ``attach_position_details`` 상세."""
        return {
            "trade_id": "T-1001", "journal_trade_id": "T-1001", "symbol": "005930",
            "entry_price": 71000.0, "actual_avg_entry": 71000.0, "current_price": 74500.0,
            "r_now": 1.75, "mfe_r": 2.1, "mae_r": -0.4,
            "active_sl": 70500.0, "initial_stop": 69000.0, "tp1_done": True,
            "position_state": "TP1_TAKEN", "next_action": "",
            "strategy_id": "S04_swing_breakout", "situation": "TREND_CONTINUATION",
            "target_policy": "RUNNER_TRAIL",
            "originating_scenario_id": "SCN-9001",
            "originating_scenario_revision": "rev-3",
            "bar_revision": "bar-20260902",
            "qty_initial": 30, "qty_open": 15, "qty_added_total": 0,
            "per_share_risk": 2000.0, "total_1r_frozen": 60000.0,
            "ownership": "BOT_SHADOW", "execution_authority": "SHADOW_ONLY",
            "style_at_entry": "SWING",
            "_position_detail": {
                "position_id": "T-1001", "symbol": "005930",
                "originating_scenario_status": "PINNED",
                "originating_scenario": {
                    "scenario_id": "SCN-9001", "scenario_revision": "rev-3",
                    "playbook": "SWING_BREAKOUT", "entry_band": [70500.0, 71500.0],
                    "legs": [{"leg": 1, "entry_price": 71000.0, "source": "structure"}],
                    "planned_stop": 69000.0, "planned_target": 78000.0,
                    "valid_until": "2026-09-05T06:00:00+00:00",
                    "invalidation_predicates": ["CLOSE_BELOW_SUPPORT"],
                },
                "invariants": {"stop_monotonic": True, "quantity_valid": True},
            },
        }

    def _candidate(self, *, scenario_id: str = "SCN-9001", bar: str = "bar-20260902") -> dict:
        return {
            "symbol": "005930", "candidate_id": "CAND-77", "bar_revision": bar,
            "thesis_text": "20일 신고가 눌림 후 재돌파 대기", "thesis_state": "READY",
            "expected_path": "BREAK_AND_RUN", "invalidation": ["LOSE_TRIGGER_LEVEL"],
            "do_not_chase_above": 73000.0,
            "scenario_match_set": {
                "candidate_id": "CAND-77", "symbol": "005930",
                "outcomes": [
                    {"scenario_id": scenario_id, "revision": "rev-3", "status": "SUPPORTED"}
                ],
            },
        }

    def _write(self, snapshot_path, *, rows, items):
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        write_json(snapshot_path, _surface_doc(
            positions={
                "rows": list(rows), "book_source": "shadow_book",
                "blank_reason": None, "error": None,
            },
            candidates={
                "latest_file": "KR_PREMARKET_20260902.json", "count": len(items),
                "top": [], "items": list(items), "trading_date": "2026-09-02",
                "blank_reason": None, "error": None,
            },
        ))

    # ------------------------------------------------------------------ ① 6섹션
    def test_a_pinned_position_yields_six_sections_from_the_ledger(
        self, dirs, snapshot_path, tmp_path,
    ):
        self._write(snapshot_path, rows=[self._row()], items=[self._candidate()])

        body = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/position_narrative"
        ).json()

        assert body["schema"] == "position_narrative_api.v1"
        assert body["status"] == "PRESENT" and body["available"] is True
        assert body["authority"] == "ADVISORY_ONLY" and body["display_only"] is True
        assert body["count"] == 1 and body["skipped"] == []
        row = body["rows"][0]
        assert row["schema_version"] == "position_narrative.v1"
        assert row["position_id"] == "T-1001" and row["symbol"] == "005930"
        assert (row["sleeve"], row["sleeve_source"]) == ("SWING", "POSITION_STYLE_AT_ENTRY")
        assert row["book_lane"] == "MAIN" and row["comparison_arm"] is None
        assert row["authority"] == "ADVISORY_ONLY" and row["display_only_note"]
        assert [section["name"] for section in row["sections"]] == [
            "ENTRY_RATIONALE", "ORIGINAL_SCENARIO", "CURRENT_STATE",
            "INVALIDATION", "NEXT_ACTION", "R_PROGRESS",
        ]
        sections = {section["name"]: section for section in row["sections"]}
        entry = " ".join(sections["ENTRY_RATIONALE"]["sentences"])
        assert "SWING_BREAKOUT" in entry and "20일 신고가 눌림 후 재돌파 대기" in entry
        assert "SCN-9001" in " ".join(sections["ORIGINAL_SCENARIO"]["sentences"])
        assert sections["ENTRY_RATIONALE"]["health"] == "VALID"
        assert sections["ORIGINAL_SCENARIO"]["health"] == "VALID"
        assert sections["CURRENT_STATE"]["health"] == "VALID"
        # 모든 fact 는 출처 실명을 갖고, 문장은 그 fact 만 인용한다(날조 3중 차단은 D1 소관).
        assert row["facts"] and all(fact["source"] for fact in row["facts"])
        assert row["inputs"]["detail_status"] == "PINNED"
        assert row["inputs"]["candidate_match"]["status"] == "MATCHED"
        assert row["inputs"]["candidate_match"]["candidate_id"] == "CAND-77"
        assert row["inputs"]["row_source"] == "surface_snapshot.positions.rows"

    def test_a_single_position_can_be_fetched_by_id(self, dirs, snapshot_path, tmp_path):
        self._write(snapshot_path, rows=[self._row()], items=[self._candidate()])
        client = self._client(dirs, snapshot_path, tmp_path)

        body = client.get("/api/position_narrative", params={"position_id": "T-1001"}).json()
        missing = client.get("/api/position_narrative", params={"position_id": "T-9"}).json()

        assert body["count"] == 1 and body["rows"][0]["position_id"] == "T-1001"
        assert missing["status"] == "NOT_FOUND" and missing["rows"] == []
        assert "T-9" in missing["blank_reason"]

    # ------------------------------------------------------------------ ② identity
    def test_a_todays_candidate_with_a_different_scenario_is_not_substituted(
        self, dirs, snapshot_path, tmp_path,
    ):
        """같은 종목이라는 이유로 오늘 후보를 붙이면 진입 논지가 오늘 논지로 바뀐다(날조)."""
        self._write(
            snapshot_path, rows=[self._row()],
            items=[self._candidate(scenario_id="SCN-OTHER")],
        )

        row = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/position_narrative"
        ).json()["rows"][0]

        match = row["inputs"]["candidate_match"]
        assert match["status"] == "NO_IDENTITY_MATCH" and match["candidate_id"] is None
        assert match["symbol_item_count"] == 1 and "대체하지 않" in match["blank_reason"]
        assert "20일 신고가 눌림 후 재돌파 대기" not in json.dumps(row, ensure_ascii=False)

    def test_a_different_bar_revision_is_not_substituted_either(
        self, dirs, snapshot_path, tmp_path,
    ):
        self._write(
            snapshot_path, rows=[self._row()], items=[self._candidate(bar="bar-20260903")],
        )

        row = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/position_narrative"
        ).json()["rows"][0]

        assert row["inputs"]["candidate_match"]["status"] == "NO_IDENTITY_MATCH"

    def test_a_position_without_a_scenario_identity_says_so(
        self, dirs, snapshot_path, tmp_path,
    ):
        row_doc = self._row()
        del row_doc["originating_scenario_id"]
        row_doc["_position_detail"]["originating_scenario"] = None
        row_doc["_position_detail"]["originating_scenario_status"] = "MISSING"
        self._write(snapshot_path, rows=[row_doc], items=[self._candidate()])

        row = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/position_narrative"
        ).json()["rows"][0]
        sections = {section["name"]: section for section in row["sections"]}

        assert row["inputs"]["candidate_match"]["status"] == "NO_SCENARIO_IDENTITY"
        assert row["inputs"]["detail_status"] == "MISSING"
        # 시나리오는 재구성하지 않는다 — 빈 섹션 + 사유(접어 숨기지 않는다).
        assert sections["ORIGINAL_SCENARIO"]["health"] != "VALID"
        assert sections["ORIGINAL_SCENARIO"]["blank_reason"]

    # ------------------------------------------------------------------ ③ 결손 정직
    def test_no_positions_is_missing_with_a_reason(self, dirs, snapshot_path, tmp_path):
        body = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/position_narrative"
        ).json()

        assert body["status"] == "MISSING" and body["available"] is False
        assert body["rows"] == [] and body["blank_reason"]

    def test_a_broken_snapshot_is_broken_not_empty(self, dirs, snapshot_path, tmp_path):
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        snapshot_path.write_text("{corrupt", encoding="utf-8")

        body = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/position_narrative"
        ).json()

        assert body["status"] == "BROKEN" and body["rows"] == []
        assert body["blank_reason"]

    # ------------------------------------------------------------------ ④ 비교군 분리
    def test_us_main_book_and_comparison_arms_stay_in_separate_lanes(
        self, dirs, snapshot_path, tmp_path,
    ):
        us_state = tmp_path / "us" / "state"
        us_state.mkdir(parents=True)
        book = {
            "positions": {"AAPL": {
                "trade_id": "US-42", "symbol": "AAPL", "strategy_id": "US01_gap_follow",
                "qty": 10, "avg_price": 190.25, "last_price": 196.4,
                "initial_stop": 186.0, "stop": 186.0, "target": 205.5,
                "entry_ts": "2026-09-02T14:31:00+00:00",
                "entry_trading_date": "2026-09-02",
            }},
            "realized_net_usd_total": 0.0,
        }
        write_json(us_state / "us_shadow_book.json", book)
        arm_book = json.loads(json.dumps(book))
        arm_book["positions"]["RPRX"] = dict(
            arm_book["positions"].pop("AAPL"), symbol="RPRX", trade_id="US-ARM-7",
        )
        arm_dir = us_state / "comparison_arms" / "rule_eligible_all"
        arm_dir.mkdir(parents=True)
        write_json(arm_dir / "us_shadow_book.json", arm_book)
        self._write(snapshot_path, rows=[], items=[])

        body = self._client(
            dirs, snapshot_path, tmp_path, us_state_dir=us_state,
        ).get("/api/position_narrative").json()
        lanes = {row["symbol"]: row for row in body["rows"]}

        assert set(lanes) == {"AAPL", "RPRX"}
        assert lanes["AAPL"]["book_lane"] == "MAIN"
        assert lanes["AAPL"]["market"] == "US"
        assert lanes["RPRX"]["book_lane"] == "COMPARISON_ARM"
        assert lanes["RPRX"]["comparison_arm"] == "RULE_ELIGIBLE_ALL"
        assert "comparison[RULE_ELIGIBLE_ALL]" in lanes["RPRX"]["inputs"]["row_source"]
        # 미장에는 후보 thesis 축이 없다 — 없는 것을 붙이지 않고 사유로 남긴다.
        assert lanes["AAPL"]["inputs"]["candidate_match"]["status"] == "UNSUPPORTED_MARKET"
        state = {
            section["name"]: section
            for section in lanes["RPRX"]["sections"]
        }["CURRENT_STATE"]
        assert any("비교군" in sentence for sentence in state["sentences"])

    # ------------------------------------------------------------------ ⑤ 권한·읽기전용
    def test_route_is_advisory_only_and_read_only(self, dirs, snapshot_path, tmp_path):
        client = self._client(dirs, snapshot_path, tmp_path)
        assert client.post("/api/position_narrative").status_code == 405

        src = _route_src("position_narrative_state")
        assert "ADVISORY_ONLY" in src
        for forbidden in ("write_json", "open(", "subprocess", "requests", "httpx"):
            assert forbidden not in src, f"판독 전용 라우트에 {forbidden} 이 있다"


class TestCandidateGradeForward:
    """S9(d): /api/candidate_grade_forward — 등급/역행 태그 forward 정산 직독.

    §3-O 소비자 배선 잠금: 생산자(``trade.learn.measurement.candidate_grade_forward``)가 쓴 그
    파일을 라우트가 실제로 읽어 등급별 표본·평균·rank-IC·역행 상대수익을 낸다. 표본 미달이면
    ``INSUFFICIENT_SAMPLE`` 사유가 그대로 나가고(방향 무결론), 부재는 사유와 함께 정직 반환한다.
    """

    @staticmethod
    def _calendar() -> list[str]:
        """합성 거래일 11개 — "캐시에 있는 날짜의 순서"가 곧 거래일이라는 규약 그대로."""
        return [f"202606{day:02d}" for day in range(1, 12)]

    def _client(self, dirs, snapshot_path, learning_dir):
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, learning_dir=learning_dir,
            surface_snapshot_path=snapshot_path,
        ))

    def _write_report(self, learning_dir):
        from stockbot.learning.measurement import candidate_grade_forward as gf
        from stockbot.shared.contracts.candidate_schema import (
            SCHEMA_VERSION,
            GradeMeasurementContract,
            parse_candidate_file,
        )
        from stockbot.shared.contracts.daily_bar import DailyBar

        contract = GradeMeasurementContract(horizon_days=3)
        family = {
            "liquidity": 50.0, "volume": 50.0, "trend": 50.0, "level": 50.0,
            "event": 50.0, "regime": 50.0, "risk": 50.0, "playbook": 50.0,
        }

        def row(symbol: str, rank: int, grade: str, votes: list[str]) -> dict[str, Any]:
            return {
                "symbol": symbol, "rank": rank, "context_score": 50.0,
                "intraday_potential_score": 50.0, "swing_context_score": 50.0,
                "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": dict(family),
                "allowed_playbooks": [], "key_levels": {}, "activation_required": [],
                "risk_flags": [], "engine_votes": votes,
                "candidate_grade": {
                    "grade": grade, "axes_hit": [], "axes_missing": [],
                    "basis": "UNMEASURED_PRIOR",
                    "measurement_contract": contract.to_dict(),
                },
            }

        document = parse_candidate_file({
            "schema_version": SCHEMA_VERSION, "trading_date": "2026-06-02", "market": "KR",
            "scan_mode": "CLOSE", "created_at_utc": "2026-06-02T07:00:00+00:00",
            "expires_at": "2026-06-02T23:00:00+00:00",
            "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
            "candidates": [
                row("000001", 1, "A", [gf.COUNTER_TREND_TAGS[0]]),
                row("000002", 2, "B", []),
                row("000003", 3, "C", []),
            ],
        })
        steps = {"000001": 0.02, "000002": 0.005, "000003": -0.01}

        def lookup(start: str, end: str, symbol: str):
            step = steps.get(symbol)
            if step is None:
                return ()
            bars, price = [], 10_000.0
            for date in self._calendar():
                close = price * (1.0 + step)
                if start <= date <= end:
                    bars.append(DailyBar(
                        date=date, open=price, high=max(price, close),
                        low=min(price, close), close=close, volume=1000.0,
                    ))
                price = close
            return tuple(bars)

        report = gf.build_grade_forward_report(
            [("KR_CLOSE_2026-06-02.json", document)],
            calendar=self._calendar(), price_lookup=lookup,
            generated_at_utc="2026-06-10T00:00:00+00:00",
            price_source="market_ohlcv_history", price_basis_counts={"raw": 11},
            reference_horizons=(3,),
        )
        return gf.save_grade_forward_report(report, learning_dir=learning_dir)

    def test_missing_report_is_honest(self, dirs, snapshot_path, tmp_path):
        body = self._client(dirs, snapshot_path, tmp_path / "learning").get(
            "/api/candidate_grade_forward"
        ).json()
        assert body["available"] is False
        assert body["blank_reason"]
        assert body["caveats"]

    def test_measured_report_projects_grades_and_counter_trend(
        self, dirs, snapshot_path, tmp_path
    ):
        learning_dir = tmp_path / "learning"
        learning_dir.mkdir()
        self._write_report(learning_dir)

        body = self._client(dirs, snapshot_path, learning_dir).get(
            "/api/candidate_grade_forward"
        ).json()

        assert body["available"] is True
        assert body["contract"]["metric"] == "rank_ic_spearman"
        assert body["contract"]["basis"] == "NEXT_OPEN_TO_CLOSE"
        assert body["price_basis_counts"] == {"raw": 11}
        # 표본 미달 = 방향 무결론(가중 0 유지)이 화면 계약이다.
        assert body["insufficient_sample"] is True
        assert body["verdict"]["status"] == "INSUFFICIENT_SAMPLE"
        assert "0/12" in body["verdict"]["reason"] or "1/12" in body["verdict"]["reason"]

        grades = {row["grade"]: row for row in body["aggregate"]["grades"]}
        assert grades["A"]["n"] == grades["B"]["n"] == grades["C"]["n"] == 1
        assert (
            grades["A"]["mean_return"] > grades["B"]["mean_return"]
            > grades["C"]["mean_return"]
        )
        # 등급 순서와 수익 순서가 정확히 일치하는 fixture → rank-IC = +1.
        assert body["aggregate"]["rank_ic_mean"] == pytest.approx(1.0)
        contrast = body["aggregate"]["counter_trend"][0]
        assert contrast["control"] == "SAME_SCAN_NON_TAGGED_PEERS"
        assert contrast["relative_mean"] > 0

        latest = body["scans"][0]
        assert latest["entry_open_date"] == "20260603"   # 16:00 KST 결정 → 다음 세션 시가
        assert latest["primary"]["measured"] is True
        assert latest["primary"]["horizon_days"] == 3

    def test_route_is_read_only(self, dirs, snapshot_path, tmp_path):
        client = self._client(dirs, snapshot_path, tmp_path / "learning")
        assert client.post("/api/candidate_grade_forward").status_code == 405

        src = _route_src("candidate_grade_forward_state")
        for forbidden in ("write_json", "open(", "subprocess", "requests", "httpx"):
            assert forbidden not in src, f"판독 전용 라우트에 {forbidden} 이 있다"


class TestEodReviewAndUsGradeForwardRoutes:
    """S12-a2 `/api/eod_review` · S11-g `/api/us/candidate_grade_forward` — 둘 다 read-only 표면.

    생산자(워커 EOD 배치 / US 정산)가 아직 산출을 안 냈으면 offline/unavailable 을 **사유와 함께** 내고
    빈 객체로 위장하지 않는다. 라우트는 GET 전용(POST 405).
    """

    def _client(self, dirs, snapshot_path, tmp_path):
        state_dir, log_dir = dirs
        review_dir = tmp_path / "eod_review"
        review_dir.mkdir()
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path, eod_review_dir=review_dir,
        ))

    def test_eod_review_offline_honest_before_the_batch_runs(self, dirs, snapshot_path, tmp_path):
        resp = self._client(dirs, snapshot_path, tmp_path).get("/api/eod_review")
        assert resp.status_code == 200
        body = resp.json()
        assert body.get("data_status") in {"offline", "unavailable"} or body.get("available") is False
        assert body.get("blank_reason") or body.get("reason") or body.get("error")

    def test_us_candidate_grade_forward_blank_before_us_settlement(self, dirs, snapshot_path, tmp_path):
        resp = self._client(dirs, snapshot_path, tmp_path).get("/api/us/candidate_grade_forward")
        assert resp.status_code == 200
        body = resp.json()
        assert body.get("available") is False
        assert body.get("blank_reason") or body.get("reason")

    def test_both_routes_are_read_only(self, dirs, snapshot_path, tmp_path):
        client = self._client(dirs, snapshot_path, tmp_path)
        assert client.post("/api/eod_review").status_code == 405
        assert client.post("/api/us/candidate_grade_forward").status_code == 405


class TestDirectionGradeRoute:
    """W6-b/W6-g `/api/direction_grade` — 종목 상대방향 등급 2팔 정산(KR·US) 직독 표면.

    GET 전용·파일 직독·네트워크 0. 정산 리포트가 없으면 시장별 사유를 내고 빈 객체로 위장하지
    않으며, 어휘 밖 market 은 400 이다. 판독 루트는 **주입된 learning 루트**여야 한다(실 데이터
    파티션을 읽으면 테스트가 운영 산출물에 물린다).
    """

    def _client(self, dirs, snapshot_path, tmp_path) -> TestClient:
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            learning_dir=tmp_path / "learning", us_learning_dir=tmp_path / "us_learning",
        ))

    def test_blank_reason_per_market_before_the_first_worker_run(
        self, dirs, snapshot_path, tmp_path
    ):
        resp = self._client(dirs, snapshot_path, tmp_path).get("/api/direction_grade")
        assert resp.status_code == 200
        body = resp.json()
        assert [m["market"] for m in body["markets"]] == ["KR", "US"]
        for market in body["markets"]:
            assert market["available"] is False
            assert "워커 슬롯 첫 실행 전" in market["blank_reason"]
            # 판독 루트가 주입된 tmp 파티션인지(운영 data/learning 을 읽지 않는다).
            assert str(tmp_path) in market["source_file"]
        assert body["weight_note"] and body["no_probability_note"] and body["comparable_axis"]

    def test_market_filter_and_unknown_market(self, dirs, snapshot_path, tmp_path):
        client = self._client(dirs, snapshot_path, tmp_path)
        for wanted in ("KR", "us"):
            body = client.get(f"/api/direction_grade?market={wanted}").json()
            assert [m["market"] for m in body["markets"]] == [wanted.upper()]
            assert body["requested_market"] == wanted.upper()
        bad = client.get("/api/direction_grade?market=JP")
        assert bad.status_code == 400 and bad.json()["error"] == "market must be KR or US"

    def test_route_is_read_only(self, dirs, snapshot_path, tmp_path):
        assert self._client(dirs, snapshot_path, tmp_path).post(
            "/api/direction_grade").status_code == 405


class TestVixTermRoute:
    """W4-P0a — 변동성 기간구조 durable 관측 직독 라우트(재계산 0·네트워크 0·러너 독립)."""

    def _client(self, dirs, snapshot_path, tmp_path) -> TestClient:
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            observe_dir=tmp_path / "observe",
        ))

    def test_missing_observation_is_a_reason_not_an_empty_card(self, dirs, snapshot_path, tmp_path):
        resp = self._client(dirs, snapshot_path, tmp_path).get("/api/market/vix_term")
        assert resp.status_code == 200
        body = resp.json()
        assert body["status"] == "UNAVAILABLE"
        assert "수집 슬롯 미가동" in body["blank_reason"]
        assert body["decision_weight"] == 0.0

    def test_route_projects_the_durable_observation(self, dirs, snapshot_path, tmp_path):
        from stockbot.shared.paths import vix_term_structure_path

        path = vix_term_structure_path(tmp_path / "observe")
        path.parent.mkdir(parents=True, exist_ok=True)
        write_json(path, {
            "schema": "vix_term_structure.v1", "status": "OK",
            "levels": [{"key": "vix", "value": 18.4}, {"key": "vix3m", "value": 21.2}],
            "ratios": {"vix_vix3m": {"value": 0.8679}},
            "term_state": "CONTANGO", "as_of": "2026-09-04T20:15:00+00:00",
            "blank_reason": None,
        })

        body = self._client(dirs, snapshot_path, tmp_path).get("/api/market/vix_term").json()

        assert body["term_state"] == "CONTANGO"
        assert body["vix_vix3m"] == 0.8679 and body["vix"] == 18.4
        assert body["as_of"] == "2026-09-04T20:15:00+00:00"

    def test_non_finite_values_do_not_500_the_route(self, dirs, snapshot_path, tmp_path):
        """손상 파일의 리터럴 NaN 은 read_json_or_none 을 통과하지만 JSONResponse 를 깨뜨린다."""
        from stockbot.shared.paths import vix_term_structure_path

        path = vix_term_structure_path(tmp_path / "observe")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            '{"schema":"vix_term_structure.v1","status":"OK",'
            '"levels":[{"key":"vix","value":NaN}],"ratios":{"vix_vix3m":{"value":NaN}},'
            '"term_state":"UNKNOWN","as_of":"2026-09-04T20:15:00+00:00"}',
            encoding="utf-8",
        )

        resp = self._client(dirs, snapshot_path, tmp_path).get("/api/market/vix_term")

        assert resp.status_code == 200
        assert resp.json()["vix"] is None

    def test_route_is_read_only(self, dirs, snapshot_path, tmp_path):
        assert self._client(dirs, snapshot_path, tmp_path).post(
            "/api/market/vix_term"
        ).status_code == 405


class TestOpsRunnerWatchdogRoute:
    """W9 — 러너가 죽어 있을 때도 읽히는 워치독 구획이 /api/ops 로 나간다."""

    def _client(self, dirs, snapshot_path, tmp_path) -> TestClient:
        state_dir, log_dir = dirs
        return TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            observe_dir=tmp_path / "observe", ops_root=tmp_path,
        ))

    def test_ops_exposes_the_watchdog_section_with_a_reason_when_the_slot_never_ran(
        self, dirs, snapshot_path, tmp_path
    ):
        (tmp_path / "observe").mkdir(parents=True, exist_ok=True)
        body = self._client(dirs, snapshot_path, tmp_path).get("/api/ops").json()

        watchdog = body["runner_watchdog"]
        assert watchdog["available"] is False
        assert watchdog["blank_reason"] == "워커 watchdog 슬롯 미가동 또는 첫 검사 전"
        assert set(watchdog["breaker"]) == {
            "halted", "attempts_in_window", "last_result", "updated_at_utc", "blank_reason",
        }

    def test_ops_reads_the_workers_stamp_from_the_observe_root(
        self, dirs, snapshot_path, tmp_path
    ):
        observe = tmp_path / "observe"
        observe.mkdir(parents=True, exist_ok=True)
        write_json(observe / "runner_watchdog_refresh.json", {
            "schema_version": "runner_watchdog_refresh.v1",
            "checked_at_utc": "2026-09-05T02:00:00+00:00", "action": "skip_no_window",
            "reason": "outside required window", "check_interval_sec": 300.0,
        })

        watchdog = self._client(dirs, snapshot_path, tmp_path).get(
            "/api/ops"
        ).json()["runner_watchdog"]

        assert watchdog["available"] is True and watchdog["source"] == "refresh_stamp"
        assert watchdog["verdict"] == "skip_no_window"
        assert watchdog["last_check_at"] == "2026-09-05T02:00:00+00:00"


class TestPlanPage:
    """계획 페이지(대표님 2026-09-15): `/plan` 셸 + `/api/plan` plan.v1(PLAN·STATUS·CHANGELOG 직독).

    파서 계약은 `tests/unit/test_plan_reader.py` 가 맡고, 여기서는 라우트·정직한 503 만 본다.
    """

    def test_api_plan_returns_the_contract(self, client):
        r = client.get("/api/plan")
        assert r.status_code == 200
        body = r.json()
        assert body["schema_version"] == "plan.v1"
        assert set(body) >= {
            "generated_at_utc", "source_commit", "cursor", "big_picture", "slices",
            "open_items", "recent_done", "atlas_sections", "totals", "errors",
        }
        assert body["cursor"]["now"]  # STATUS 커서가 비면 화면이 "현재 위치"를 잃는다
        assert body["big_picture"] and body["slices"] and body["open_items"]["STR"]
        assert body["totals"]["open"] > 0
        assert body["atlas_sections"][0]["url"].startswith("/atlas#")

    def test_api_plan_is_read_only(self, client):
        assert client.post("/api/plan").status_code == 405

    def test_plan_page_serves_the_template_each_request(self, client, tmp_path, monkeypatch):
        import stockbot.surface.dashboard.app as app_module

        template = tmp_path / "stockbotplan.html"
        template.write_text("<html>계획 v1</html>", encoding="utf-8")
        monkeypatch.setattr(app_module, "_PLAN_TEMPLATE", template)
        assert client.get("/plan").text == "<html>계획 v1</html>"

        template.write_text("<html>계획 v2</html>", encoding="utf-8")  # 재기동 없이 반영
        assert client.get("/plan").text == "<html>계획 v2</html>"

    def test_plan_page_missing_template_is_503_with_a_reason(self, client, tmp_path, monkeypatch):
        import stockbot.surface.dashboard.app as app_module

        monkeypatch.setattr(app_module, "_PLAN_TEMPLATE", tmp_path / "absent.html")
        r = client.get("/plan")
        assert r.status_code == 503
        assert "absent.html" in r.text and "/api/plan" in r.text

    def test_desk_titlebar_links_to_the_plan_page(self, client):
        assert 'href="/plan"' in client.get("/desk").text


# ---------- S3-c 자본·회고·이벤트 3표면 (STR-1·STR-8·STR-9) ----------

@pytest.fixture
def s3c_client(tmp_path, snapshot_path):
    """세 라우트 전용 앱 — learning/state 루트를 tmp 로 가둔다(실 원장 무접촉)."""
    state_dir = tmp_path / "s3c_state"
    state_dir.mkdir()
    log_dir = tmp_path / "s3c_logs"
    log_dir.mkdir()
    learning_dir = tmp_path / "s3c_learning"
    learning_dir.mkdir()
    app = create_app(
        state_dir, log_dir, surface_snapshot_path=snapshot_path, learning_dir=learning_dir,
    )
    return TestClient(app), state_dir, learning_dir


def test_capital_route_is_offline_before_the_poller_runs(s3c_client):
    client, _state_dir, _learning_dir = s3c_client
    body = client.get("/api/capital").json()
    assert body["status"] == "OFFLINE"
    assert body["gap_krw"] is None
    assert "폴러" in body["blank_reason"]


def test_capital_route_serves_the_latest_snapshot_and_deposits(s3c_client):
    client, _state_dir, learning_dir = s3c_client
    write_json(learning_dir / "capital_samples" / "2026-09-14.json", {
        "schema_version": "capital_snapshot.v1", "kst_date": "2026-09-14",
        "observed_at": "2026-09-14T07:00:00+00:00", "status": "OK", "blank_reason": None,
        "nav_krw": "3500000",
        "components": {"cash_krw": "1000000", "cash_usd": "0", "cash_usd_krw": "0",
                       "holdings_krw": "2500000"},
        "fx": {"pair": "USD/KRW", "rate": None, "as_of": None, "age_sec": None,
               "status": "MISSING"},
        "position_count": 1,
    })
    body = client.get("/api/capital").json()
    assert body["status"] == "OK"
    assert body["latest"]["nav_krw"] == "3500000"
    assert body["deposits"] == []


def test_weekly_review_route_is_offline_then_serves_the_artifact(s3c_client):
    client, _state_dir, learning_dir = s3c_client
    assert client.get("/api/weekly_review").json()["status"] == "OFFLINE"
    write_json(learning_dir / "weekly_review" / "2026-09-13.json", {
        "schema_version": "weekly_review.v1", "week": "2026-W37",
        "period": {"start": "2026-09-07", "end": "2026-09-13"}, "forced_agenda": [],
    })
    body = client.get("/api/weekly_review").json()
    assert (body["status"], body["week"]) == ("LIVE", "2026-W37")
    assert body["available"] == ["2026-09-13"]


def test_holding_events_route_keeps_the_absent_axis_absent(s3c_client):
    from stockbot.shared.utils.time_utils import market_trading_date

    client, state_dir, _learning_dir = s3c_client
    assert client.get("/api/holding_events").json()["status"] == "OFFLINE"
    write_json(state_dir / "holding_events.v1.json", {
        "schema_version": "holding_events.v1",
        "trading_date": market_trading_date("KR"),
        "symbols": ["005930"],
        "axes": {"ex_dividend": {"status": "ABSENT", "rows": [], "blank_reason": "소스 없음"}},
    })
    body = client.get("/api/holding_events").json()
    assert body["status"] == "LIVE"
    assert body["freshness"]["age"] == 0
    assert body["axes"]["ex_dividend"]["status"] == "ABSENT"


def test_holding_events_route_calls_an_old_artifact_stale(s3c_client):
    """파일이 **있다는 사실**을 LIVE 로 읽으면 러너가 며칠 꺼져 있어도 오늘 이벤트로 보인다."""
    client, state_dir, _learning_dir = s3c_client
    write_json(state_dir / "holding_events.v1.json", {
        "schema_version": "holding_events.v1", "trading_date": "2026-01-05",
        "symbols": ["005930"], "axes": {},
    })
    body = client.get("/api/holding_events").json()
    assert body["status"] == "STALE"
    assert body["freshness"]["age"] > 1
    assert "러너 표면 갱신이 멈춰" in body["blank_reason"]


def test_holding_events_freshness_is_unknown_without_a_trading_date(s3c_client):
    client, state_dir, _learning_dir = s3c_client
    write_json(state_dir / "holding_events.v1.json", {
        "schema_version": "holding_events.v1", "symbols": [], "axes": {},
    })
    body = client.get("/api/holding_events").json()
    assert body["status"] == "UNKNOWN"
    assert body["freshness"]["age"] is None


def test_weekly_review_date_cannot_escape_the_artifact_directory(s3c_client, tmp_path):
    """``?date=`` 는 파일명 조각이다 — ``../`` 가 통하면 이 라우트가 임의 JSON 판독기가 된다."""
    client, _state_dir, learning_dir = s3c_client
    write_json(learning_dir / "weekly_review" / "2026-09-13.json", {
        "schema_version": "weekly_review.v1", "week": "2026-W37",
        "period": {"start": "2026-09-07", "end": "2026-09-13"}, "forced_agenda": [],
    })
    for probe in ("../../state/kill_switch", "..%2F..%2Fsecret", "2026-09-13/../../x"):
        r = client.get("/api/weekly_review", params={"date": probe})
        assert r.status_code == 400, probe
        assert r.json()["status"] == "BAD_REQUEST"
    # 형식은 맞지만 없는 날짜 = 404 + 가용 목록(빈 화면 금지)
    missing = client.get("/api/weekly_review", params={"date": "2020-01-01"})
    assert missing.status_code == 404
    assert missing.json()["available"] == ["2026-09-13"]
    # 정상 경로는 그대로 난다.
    ok = client.get("/api/weekly_review", params={"date": "2026-09-13"}).json()
    assert ok["status"] == "LIVE" and ok["week"] == "2026-W37"


@pytest.mark.parametrize("route", ["/api/capital", "/api/weekly_review", "/api/holding_events"])
def test_the_new_routes_are_read_only(s3c_client, route):
    client, _state_dir, _learning_dir = s3c_client
    assert client.post(route, json={}).status_code == 405
