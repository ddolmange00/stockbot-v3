"""Tests for the crypto snapshot integration into the read-only dashboard.

The crypto bot exports a ``crypto_dashboard.v2`` JSON; the dashboard reads it via
CryptoReader. Coverage: offline fallback (no export), a populated snapshot, corrupt /
wrong-schema files (must not crash -> offline), the alerts + analysis routes, and the
read-only guarantee (POST -> 405).
"""
from __future__ import annotations

import json

import pytest
from fastapi.testclient import TestClient

from dashboard.app import create_app
from dashboard.crypto_reader import CRYPTO_DASHBOARD_SCHEMA, CryptoReader


def _valid_state() -> dict:
    return {
        "schema_version": CRYPTO_DASHBOARD_SCHEMA,
        "generated_at_utc": "2026-05-31T10:00:00+00:00",
        "status": {
            "today_usdt": 1.25, "total_usdt": -2.9, "starting_balance": 5000.0,
            "current_balance": 4985.5, "balance_source": "testnet_api",
            "total_trade_count": 50, "win_trade_count": 11, "win_rate": 22.0,
            "daily": [
                {"date": "2026-05-30", "pnl": -1.0, "cumulative": -4.15},
                {"date": "2026-05-31", "pnl": 1.25, "cumulative": -2.9},
            ],
            "entry_algorithms": [
                {
                    "engine": "Day15m", "description": "1h HTF align + 15m EMA20 pullback",
                    "implemented": True, "status": "active", "active": True,
                    "symbols": ["BTCUSDT", "ETHUSDT"], "presets": ["TRIPLE_CROWN"],
                    "entry_count": 12, "closed_trades": 7, "win_rate": 57.1,
                    "avg_pnl_pct": 0.1, "last_ts": "2026-05-31T09:00:00+00:00",
                },
            ],
            "entry_algorithm_meta": {
                "implemented_count": 9, "active_count": 5, "observed_count": 3,
                "presets": ["TRIPLE_CROWN"], "performance_basis": "trade_log pair",
            },
            "recent_trades": [
                {
                    "ts": "2026-05-31T09:30:00+00:00", "symbol": "BTCUSDT", "direction": "LONG",
                    "entry_price": 68000.0, "exit_price": 68500.0, "qty": 0.01,
                    "pnl": 5.0, "net_pnl": 4.6, "signal_engine": "Day15m", "close_type": "tp1",
                },
            ],
        },
        "system": {
            "loop_running": True, "pid": 123, "cpu_pct": 1.0, "etime": "1:00",
            "state_age_min": 0.5, "kill_switch_active": False, "kill_switch_reason": None,
            "kill_switch_mode": None, "trading_mode": "aggressive",
            "active_preset": "TRIPLE_CROWN", "updated_at_utc": "2026-05-31T10:00:00+00:00",
        },
        "diagnostics": {
            "block_counts": {"fee_edge_blocked": 1013, "seq_blocked": 810},
            "top_block_reasons": [["breakeven_wr=#>ceiling=#", 1013]],
            "shadow_block_by_source": {"alt_gate": 781},
            "ghosted_pnl_pct": -0.30, "ghosted_count": 773,
            "rs_leaders": [{"symbol": "BNBUSDT", "rank": 1, "percentile": 100.0, "vs_btc_pct": 6.4}],
            "mtf_skip_reasons": {"htf_misalign": 220, "low_rvol": 22},
            "regime_by_symbol": {"BTCUSDT": "up_chop", "BNBUSDT": "up_trend"},
        },
        "alerts": [
            {"severity": "warning", "code": "entries_gated", "message": "..."},
            {"severity": "warning", "code": "low_winrate", "message": "..."},
        ],
        "analysis": {
            "gates": {
                "counts": [{"gate": "fee_edge", "count": 1013, "share_pct": 55.6}],
                "recent": [{"ts": "2026-05-31T09:00:00+00:00", "symbol": "ETHUSDT",
                            "tier": "major_alt", "side": "long", "gate": "fee_edge", "reason": "wr<ceiling"}],
                "top_reasons": [{"reason": "wr<ceiling", "count": 1013}],
                "top_symbols": [{"symbol": "ETHUSDT", "tier": "major_alt", "count": 400}],
                "by_tier": [{"tier": "btc", "count": 200, "share_pct": 11.0}],
                "total_blocks": 1823,
            },
            "ai": {
                "by_action": [{"action": "TIGHTEN_SL", "count": 4, "avg_confidence": 0.71,
                               "success_rate": 75.0, "fallback_rate": 0.0}],
                "recent": [{"ts": "2026-05-31T08:00:00+00:00", "symbol": "BTCUSDT", "tier": "btc",
                            "action": "TIGHTEN_SL", "dry_run": False, "success": True, "confidence": 0.71}],
                "dry_run": {"false": 4, "true": 1}, "success": {"true": 3},
                "fallback": {"true": 0}, "by_tier": [{"tier": "btc", "count": 4}], "total": 5,
            },
            "queue": {
                "recent": [{"ts": "2026-05-31T07:00:00+00:00", "status": "pending", "tier": "btc",
                            "env_var": "CRYPTO_SEQ_RR_ENTER_NOW", "current_value": "2.0",
                            "suggested_value": "1.8", "confidence": 0.6}],
                "status_counts": [{"status": "pending", "count": 1}], "pending_count": 1,
            },
            "shadow": {
                "recent": [{"ts": "2026-05-31T06:00:00+00:00", "status": "closed", "symbol": "BNBUSDT",
                            "tier": "major_alt", "side": "long", "score": 72, "source": "alt_gate",
                            "block_reason": "rvol_low", "pnl_pct": 0.45, "close_reason": "tp"}],
                "total": 10, "open": 3, "closed": 7, "win_rate": 57.1, "avg_pnl_pct": 0.21,
                "by_source": [{"source": "alt_gate", "count": 6}],
                "by_tier": [{"tier": "major_alt", "count": 7}],
            },
            "policy_lab": {
                "candidates": [{"symbol": "BNBUSDT", "tier": "major_alt", "source": "alt_gate",
                                "closed": 7, "win_rate": 57.1, "avg_pnl_pct": 0.21,
                                "suggested_experiment": "relax rvol gate"}],
                "keep_blocks": [{"symbol": "DOGEUSDT", "tier": "small_alt", "closed": 9,
                                 "win_rate": 22.0, "avg_pnl_pct": -0.4, "reason": "negative EV"}],
                "criteria": {"min_closed": 5, "min_win_rate": 55.0, "min_avg_pnl_pct": 0.1},
                "next_actions": ["queue BNBUSDT rvol experiment"],
            },
            "reviews": {"reviews": [], "signal_aggregate": []},
        },
    }


@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


def _client(dirs, crypto_path):
    state_dir, log_dir = dirs
    return TestClient(create_app(state_dir, log_dir, crypto_path))


# ─── reader unit ──────────────────────────────────────────────────────────

def test_reader_offline_when_missing(tmp_path):
    r = CryptoReader(tmp_path / "nope.json")
    st = r.state()
    assert st["schema_version"] == CRYPTO_DASHBOARD_SCHEMA
    assert st["system"]["loop_running"] is False
    assert any(a["code"] == "crypto_offline" for a in st["alerts"])
    # offline shape carries the v2 sub-objects so the UI renders gracefully
    assert st["status"]["recent_trades"] == []
    assert st["analysis"]["gates"]["total_blocks"] == 0


def test_reader_valid(tmp_path):
    p = tmp_path / "crypto_dashboard.json"
    p.write_text(json.dumps(_valid_state()), encoding="utf-8")
    r = CryptoReader(p)
    st = r.state()
    assert st["status"]["total_trade_count"] == 50
    assert st["status"]["recent_trades"][0]["symbol"] == "BTCUSDT"
    assert st["diagnostics"]["block_counts"]["fee_edge_blocked"] == 1013
    assert r.alerts()[0]["code"] == "entries_gated"
    assert r.analysis()["gates"]["total_blocks"] == 1823


def test_reader_corrupt_falls_back(tmp_path):
    p = tmp_path / "crypto_dashboard.json"
    p.write_text("{ not json", encoding="utf-8")
    assert CryptoReader(p).state()["system"]["loop_running"] is False


def test_reader_wrong_schema_falls_back(tmp_path):
    p = tmp_path / "crypto_dashboard.json"
    p.write_text(json.dumps({"schema_version": "crypto_dashboard.v999"}), encoding="utf-8")
    st = CryptoReader(p).state()
    assert any(a["code"] == "crypto_offline" for a in st["alerts"])


def test_analysis_offline_when_missing(tmp_path):
    a = CryptoReader(tmp_path / "nope.json").analysis()
    assert a["ai"]["total"] == 0
    assert a["shadow"]["recent"] == []
    assert a["policy_lab"]["candidates"] == []


# ─── routes ─────────────────────────────────────────────────────────────

def test_api_crypto_offline(dirs, tmp_path):
    client = _client(dirs, tmp_path / "missing.json")
    resp = client.get("/api/crypto")
    assert resp.status_code == 200
    assert resp.json()["system"]["loop_running"] is False


def test_api_crypto_populated(dirs, tmp_path):
    p = tmp_path / "crypto_dashboard.json"
    p.write_text(json.dumps(_valid_state()), encoding="utf-8")
    client = _client(dirs, p)
    body = client.get("/api/crypto").json()
    assert body["status"]["win_rate"] == 22.0
    assert body["status"]["current_balance"] == 4985.5
    assert body["diagnostics"]["rs_leaders"][0]["symbol"] == "BNBUSDT"
    alerts = client.get("/api/crypto/alerts").json()
    assert {a["code"] for a in alerts} == {"entries_gated", "low_winrate"}


def test_api_crypto_analysis(dirs, tmp_path):
    p = tmp_path / "crypto_dashboard.json"
    p.write_text(json.dumps(_valid_state()), encoding="utf-8")
    client = _client(dirs, p)
    analysis = client.get("/api/crypto/analysis").json()
    assert analysis["gates"]["total_blocks"] == 1823
    assert analysis["ai"]["by_action"][0]["action"] == "TIGHTEN_SL"
    assert analysis["shadow"]["closed"] == 7
    assert analysis["policy_lab"]["candidates"][0]["symbol"] == "BNBUSDT"


def test_index_serves_crypto_html(dirs, tmp_path):
    client = _client(dirs, tmp_path / "x.json")
    r = client.get("/")
    assert r.status_code == 200
    # the three crypto pages must be explicitly labelled CRYPTO (not ambiguous)
    assert "크립토 매매현황" in r.text
    assert "크립토 핵심 진단" in r.text
    assert "크립토 자세한 진단" in r.text


def test_crypto_routes_read_only(dirs, tmp_path):
    client = _client(dirs, tmp_path / "x.json")
    assert client.post("/api/crypto").status_code == 405
    assert client.post("/api/crypto/alerts").status_code == 405
    assert client.post("/api/crypto/analysis").status_code == 405


def test_index_has_no_trade_controls(dirs, tmp_path):
    client = _client(dirs, tmp_path / "x.json")
    html = client.get("/").text.lower()
    assert "<form" not in html
    assert 'method="post"' not in html
