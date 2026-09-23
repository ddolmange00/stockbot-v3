"""Regenerate ``python_expected.json`` — the answers of the Python dashboard
rules for the synthetic files in ``sources/``, which the Rust legacy importer
(``stock_host::legacy_import``) must reproduce.

Run from the repository root with the project interpreter:

    .venv\\Scripts\\python.exe rust\\stock-host\\tests\\fixtures\\legacy\\gen_python_expected.py

Reads only ``sources/`` (synthetic, no repository data); writes only
``python_expected.json`` next to this script. Every value comes from calling
the real Python function — nothing is re-implemented here:

* ``UniverseReader.search``                         (dashboard/universe_reader.py)
* ``_data_freshness`` / ``_offline_snapshot``       (dashboard/surface_reader.py)
* ``derive_alerts``                                 (dashboard/app.py)
* ``load_owner_requests`` + ``project_owner_requests`` (surface/owner_requests.py)
* ``load_term_structure`` + ``project_for_facts``   (markets/us/sources/vix_term_structure.py)
* ``kill_active_from_state``                        (shared/contracts/operator_control.py)
* ``OpsReader._runner_watchdog``                    (dashboard/ops_reader.py)
"""
from __future__ import annotations

import json
import sys
from datetime import UTC, datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[4]
sys.path.insert(0, str(REPO))

from stockbot.markets.us.sources.vix_term_structure import (  # noqa: E402
    load_term_structure,
    project_for_facts,
)
from stockbot.shared.contracts.operator_control import kill_active_from_state  # noqa: E402
from stockbot.surface.dashboard.app import derive_alerts  # noqa: E402
from stockbot.surface.dashboard.ops_reader import OpsReader  # noqa: E402
from stockbot.surface.dashboard.surface_reader import (  # noqa: E402
    _data_freshness,
    _offline_snapshot,
)
from stockbot.surface.dashboard.universe_reader import UniverseReader  # noqa: E402
from stockbot.surface.owner_requests import (  # noqa: E402
    load_owner_requests,
    project_owner_requests,
)

SOURCES = HERE / "sources"

#: The clocks the Rust tests use (``tests/surface_read_models.rs``).
NOW = {
    # 2 minutes after the export: DEGRADED (a BROKEN and a STALE section).
    "A": datetime(2026, 9, 23, 3, 2, 0, tzinfo=UTC),
    # Two days later: the export is STALE, VIX is past 36 h, the kill switch auto-released.
    "B": datetime(2026, 9, 25, 0, 0, 0, tzinfo=UTC),
}

SEARCH_CASES: list[tuple[str, int]] = [
    ("", 30),
    ("   ", 30),
    ("005930", 30),
    ("0059", 30),
    ("삼성", 30),
    ("삼성", 1),
    ("kr", 30),
    ("KR모", 30),
    ("123", 30),
    ("['x']", 30),
    ("카카오", 30),
    ("aapl", 30),
    ("AAPL", 30),
    ("apple", 30),
    ("애플", 30),
    ("a", 30),
    ("a", 0),
    ("a", 100),
    ("a", -5),
    ("zzz", 30),
    ("brk.b", 30),
    (" msft ", 30),
    ("ß", 30),
    ("i̇st", 30),
    ("istanbul", 30),
    ("strasse", 30),
    ("straße", 30),
    ("42", 30),
    ("00088k", 30),
    ("s&p", 30),
    ("hathaway", 30),
    ("동화", 30),
]


def _search() -> list[dict]:
    reader = UniverseReader(SOURCES)
    out = []
    for query, limit in SEARCH_CASES:
        result = reader.search(query, limit=limit)
        out.append({
            "q": query,
            "limit": limit,
            "query": result["query"],
            "results": [
                {key: row[key] for key in ("code", "name", "market", "analysis_market")}
                for row in result["results"]
            ],
            "universe_count": result["universe_count"],
            "blank_reason": result["blank_reason"],
        })
    return out


def _surface() -> dict:
    raw = json.loads((SOURCES / "surface_snapshot.json").read_text(encoding="utf-8"))
    out = {}
    for tag, now in NOW.items():
        snapshot = dict(raw)
        snapshot["data_status"] = "live"
        snapshot["data_freshness"] = _data_freshness(snapshot, now=now)
        out[tag] = {
            "freshness": snapshot["data_freshness"],
            "alerts": derive_alerts(snapshot),
        }
    offline = _offline_snapshot(
        data_status="offline", reason="표면 스냅샷 없음(정상 — 봇 export 전).", error=None,
    )
    out["offline"] = {
        "freshness": offline["data_freshness"],
        "alerts": derive_alerts(offline),
    }
    return out


def _controls() -> dict:
    kill = json.loads((SOURCES / "kill_switch.json").read_text(encoding="utf-8"))
    pause = json.loads((SOURCES / "entry_pause.json").read_text(encoding="utf-8"))
    return {
        tag: {
            "kill_active": kill_active_from_state(kill, file_exists=True, now=now),
            "entry_paused": kill_active_from_state(pause, file_exists=True, now=now),
        }
        for tag, now in NOW.items()
    }


def _watchdog() -> dict:
    block = OpsReader(SOURCES, state_dir=SOURCES, observe_dir=SOURCES)._runner_watchdog()
    return {
        key: block[key]
        for key in (
            "available", "source", "last_check_at", "verdict", "runner_alive",
            "heartbeat_age_sec", "blank_reason",
        )
    }


def main() -> None:
    expected = {
        "generator": "rust/stock-host/tests/fixtures/legacy/gen_python_expected.py",
        "now": {tag: now.isoformat() for tag, now in NOW.items()},
        "search": _search(),
        "surface": _surface(),
        "owner_requests": project_owner_requests(load_owner_requests(SOURCES)),
        "vix": {
            tag: project_for_facts(load_term_structure(SOURCES), now=now)
            for tag, now in NOW.items()
        },
        "controls": _controls(),
        "watchdog": _watchdog(),
    }
    target = HERE / "python_expected.json"
    target.write_text(
        json.dumps(expected, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {target}")


if __name__ == "__main__":
    main()
