"""Reads the crypto bot's exported ``crypto_dashboard.v2`` snapshot -- read-only.

The crypto bot (separate repo, CRYPTO_PROJECT) is a separate process; it cannot share
this loop's in-process state. Instead it *exports* a single self-describing JSON
(``crypto_dashboard.v2``, produced by the crypto bot's ops exporter) which this
dashboard merely reads. Decoupled by a versioned contract, mirroring how SurfaceReader
reads the stock trade runner's surface snapshot.

Absent / corrupt / wrong-schema -> an honest offline state (never raises, never fabricates).
Path comes from the caller (env ``CRYPTO_DASHBOARD_STATE``); this file hardcodes nothing.
"""
from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any
from urllib.error import HTTPError, URLError
from urllib.request import urlopen

from trade.shared.utils.atomic_json import read_json_or_none

CRYPTO_DASHBOARD_SCHEMA = "crypto_dashboard.v2"
_VALID_INTERVALS = ("1m", "5m", "15m", "1h", "4h", "1d")


def _fetch_testnet_klines(symbol: str, interval: str, limit: int) -> list[dict[str, Any]]:
    """Binance futures testnet public klines (no auth) — same venue as the bot's fills.

    symbol/interval/limit are sanitized by the caller; host is fixed → no SSRF surface.
    Returns Lightweight-Charts-shaped rows (time in seconds, ascending). [] on any failure.
    """
    url = (
        "https://testnet.binancefuture.com/fapi/v1/klines"
        f"?symbol={symbol}&interval={interval}&limit={limit}"
    )
    try:
        with urlopen(url, timeout=6) as resp:  # fixed host, sanitized query
            raw = json.loads(resp.read().decode("utf-8"))
    except (URLError, HTTPError, TimeoutError, OSError, ValueError):
        return []
    if not isinstance(raw, list):
        return []
    out: list[dict[str, Any]] = []
    for k in raw:
        try:
            out.append({
                "time": int(k[0]) // 1000,
                "open": float(k[1]), "high": float(k[2]),
                "low": float(k[3]), "close": float(k[4]),
            })
        except (IndexError, TypeError, ValueError):
            continue
    return out


def _offline_status() -> dict[str, Any]:
    return {
        "today_usdt": 0.0,
        "total_usdt": 0.0,
        "starting_balance": None,
        "current_balance": None,
        "balance_source": None,
        "total_trade_count": 0,
        "win_trade_count": 0,
        "win_rate": None,
        "daily": [],
        "entry_algorithms": [],
        "entry_algorithm_meta": {
            "implemented_count": 0,
            "active_count": 0,
            "observed_count": 0,
            "presets": [],
            "performance_basis": None,
        },
        "recent_trades": [],
        "open_positions": [],
    }


def _offline_system() -> dict[str, Any]:
    return {
        "loop_running": False,
        "pid": None,
        "cpu_pct": None,
        "etime": None,
        "state_age_min": None,
        "kill_switch_active": False,
        "kill_switch_reason": None,
        "kill_switch_mode": None,
        "trading_mode": "unknown",
        "active_preset": "unknown",
        "updated_at_utc": None,
    }


def _offline_diagnostics() -> dict[str, Any]:
    return {
        "block_counts": {},
        "top_block_reasons": [],
        "shadow_block_by_source": {},
        "ghosted_pnl_pct": None,
        "ghosted_count": 0,
        "rs_leaders": [],
        "mtf_skip_reasons": {},
        "regime_by_symbol": {},
    }


def _offline_analysis() -> dict[str, Any]:
    return {
        "gates": {
            "counts": [],
            "recent": [],
            "top_reasons": [],
            "top_symbols": [],
            "by_tier": [],
            "total_blocks": 0,
        },
        "ai": {
            "by_action": [],
            "recent": [],
            "dry_run": {},
            "success": {},
            "fallback": {},
            "by_tier": [],
            "total": 0,
        },
        "queue": {"recent": [], "status_counts": [], "pending_count": 0},
        "shadow": {
            "recent": [],
            "total": 0,
            "open": 0,
            "closed": 0,
            "win_rate": None,
            "avg_pnl_pct": None,
            "by_source": [],
            "by_tier": [],
        },
        "policy_lab": {
            "candidates": [],
            "keep_blocks": [],
            "criteria": {},
            "next_actions": [],
        },
        "reviews": {"reviews": [], "signal_aggregate": []},
    }


def _offline_state(reason: str) -> dict[str, Any]:
    """Honest offline crypto snapshot -- the bot is not exporting (no fabricated numbers)."""
    return {
        "schema_version": CRYPTO_DASHBOARD_SCHEMA,
        "generated_at_utc": None,
        "status": _offline_status(),
        "system": _offline_system(),
        "diagnostics": _offline_diagnostics(),
        "alerts": [
            {"severity": "warning", "code": "crypto_offline", "message": reason},
        ],
        "analysis": _offline_analysis(),
        "chart_markers": {},
    }


class CryptoReader:
    """Reads the crypto export JSON; offline fallback on any failure."""

    def __init__(self, state_path: str | Path) -> None:
        self._path = Path(state_path)

    def state(self) -> dict[str, Any]:
        try:
            raw = read_json_or_none(self._path)
        except (json.JSONDecodeError, OSError):
            return _offline_state("export 파일 손상")
        if raw is None:
            return _offline_state("export 파일 없음 — 크립토 봇 export 미실행/경로 확인")
        if raw.get("schema_version") != CRYPTO_DASHBOARD_SCHEMA:
            return _offline_state(f"스키마 불일치: {raw.get('schema_version')}")
        return raw

    def alerts(self) -> list[dict[str, Any]]:
        st = self.state()
        alerts = st.get("alerts")
        return alerts if isinstance(alerts, list) else []

    def analysis(self) -> dict[str, Any]:
        st = self.state()
        analysis = st.get("analysis")
        return analysis if isinstance(analysis, dict) else _offline_analysis()

    def chart(self, symbol: str, interval: str, limit: int) -> dict[str, Any]:
        """Candles (live testnet klines) + entry/exit markers (from the snapshot)."""
        sym = re.sub(r"[^A-Z0-9]", "", str(symbol or "").upper())[:20] or "BTCUSDT"
        iv = interval if interval in _VALID_INTERVALS else "4h"
        try:
            lim = max(50, min(int(limit or 300), 1000))
        except (TypeError, ValueError):
            lim = 300
        candles = _fetch_testnet_klines(sym, iv, lim)
        cm = self.state().get("chart_markers")
        cm = cm if isinstance(cm, dict) else {}
        markers = cm.get(sym, [])
        return {
            "symbol": sym,
            "interval": iv,
            "candles": candles,
            "markers": markers if isinstance(markers, list) else [],
            "symbols": sorted(cm.keys()),
            "source": "testnet" if candles else "unavailable",
        }
