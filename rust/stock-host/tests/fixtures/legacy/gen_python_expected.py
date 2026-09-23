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

and, for the plan/UI.md §15 read models (``stage1``; the sources come from
``gen_stage1_sources.py``):

* ``scan_freshness`` / ``_age_minutes``             (surface/surface_export.py)
* ``AutoDeskReader._kr_pipeline_block`` / ``_positions_block`` / ``_trade_event``
  and ``auto_desk_reader._iter_jsonl``              (dashboard/auto_desk_reader.py)
* ``UsEntryDenyReader._book``                       (dashboard/us_entry_deny_reader.py)
* ``UsShadowPerfReader._open_rows``                 (dashboard/us_shadow_perf_reader.py)
* ``UsObserveReader.state``                         (dashboard/us_observe_reader.py)
* ``MarketBriefStore.catalog``                      (analysis/market_brief_store.py)
* ``is_expired`` / ``market_trading_date``          (shared/utils/time_utils.py)
* ``build_market_context`` ``data_sources.investor_flow`` (markets/kr/market_context/market_context_builder.py)
"""
from __future__ import annotations

import json
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[4]
sys.path.insert(0, str(REPO))

from stockbot.analysis.market_brief_store import MarketBriefStore  # noqa: E402
from stockbot.markets.kr.market_context.market_context_builder import (  # noqa: E402
    build_market_context,
)
from stockbot.markets.us.sources.vix_term_structure import (  # noqa: E402
    load_term_structure,
    project_for_facts,
)
from stockbot.shared.contracts.operator_control import kill_active_from_state  # noqa: E402
from stockbot.shared.utils.time_utils import is_expired, market_trading_date  # noqa: E402
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay  # noqa: E402
from stockbot.surface.dashboard.app import derive_alerts  # noqa: E402
from stockbot.surface.dashboard.auto_desk_reader import AutoDeskReader, _iter_jsonl  # noqa: E402
from stockbot.surface.dashboard.ops_reader import OpsReader  # noqa: E402
from stockbot.surface.dashboard.surface_reader import (  # noqa: E402
    _data_freshness,
    _offline_snapshot,
)
from stockbot.surface.dashboard.universe_reader import UniverseReader  # noqa: E402
from stockbot.surface.dashboard.us_entry_deny_reader import UsEntryDenyReader  # noqa: E402
from stockbot.surface.dashboard.us_observe_reader import UsObserveReader  # noqa: E402
from stockbot.surface.dashboard.us_shadow_perf_reader import UsShadowPerfReader  # noqa: E402
from stockbot.surface.owner_requests import (  # noqa: E402
    load_owner_requests,
    project_owner_requests,
)
from stockbot.surface.surface_export import _age_minutes, scan_freshness  # noqa: E402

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


#: `(asof, now)` pairs around the scan-freshness thresholds (26 h, 90 h) and
#: `_age_minutes`'s rounding; `None`/garbage asof is "unknown".
FRESHNESS_CASES: list[tuple[str | None, datetime]] = [
    ("2026-09-23T03:00:00+00:00", NOW["A"]),
    ("2026-09-22T01:00:00Z", NOW["A"]),
    ("2026-09-22T01:02:00+00:00", NOW["A"]),
    ("2026-09-22T01:01:57+00:00", NOW["A"]),
    ("2026-09-22T01:01:56+00:00", NOW["A"]),
    ("2026-09-19T09:02:00+00:00", NOW["A"]),
    ("2026-09-19T09:01:56+00:00", NOW["A"]),
    ("2026-09-19T08:00:00", NOW["A"]),
    ("2026-09-23T12:00:00+09:00", NOW["A"]),
    ("2026-09-24T00:00:00+00:00", NOW["A"]),
    (None, NOW["A"]),
    ("garbage", NOW["A"]),
]


def _stage1() -> dict:
    snapshot = json.loads((SOURCES / "surface_snapshot.json").read_text(encoding="utf-8"))
    reader = AutoDeskReader(
        snapshot_fn=lambda: snapshot, control_fn=dict, ledger_dir=SOURCES, us_ledger_dir=SOURCES,
    )
    pipeline = reader._kr_pipeline_block(snapshot)
    positions = reader._positions_block("KR", snapshot)
    partitions = {}
    for name in ("kr_trade_events/trade_events-2026-09-23.jsonl", "kr_trade_events/trade_events-2026-09-22.jsonl",
                 "us_trade_events/trade_events-2026-09-22.jsonl"):
        rows, malformed, error = _iter_jsonl(SOURCES / name)
        events = [AutoDeskReader._trade_event(row) for row in rows]
        partitions[name] = {
            "rows": len(rows),
            "fills": sum(1 for event in events if event is not None and event["kind"] == "FILL"),
            "malformed": malformed,
            "error": error,
        }
    book = UsEntryDenyReader(SOURCES, SOURCES)._book()
    band_states: dict[str, int] = {}
    for row in book["pending"]:
        key = str(row.get("band_state") or "UNKNOWN")
        band_states[key] = band_states.get(key, 0) + 1
    raw_book = json.loads((SOURCES / "us_shadow_book.json").read_text(encoding="utf-8"))
    open_rows = UsShadowPerfReader(SOURCES, SOURCES)._open_rows(raw_book)
    observe = {}
    for tag, now in NOW.items():
        state = UsObserveReader(SOURCES / "us_candidates").state(now=now)
        evidence = state.get("scan_run_evidence") or {}
        observe[tag] = {
            key: state.get(key)
            for key in ("available", "latest_file", "trading_date", "observed_trading_date", "scan_mode",
                        "created_at_utc", "count", "expired", "expires_at", "error", "blank_reason")
        } | {
            "evidence": {key: evidence.get(key) for key in
                         ("universe_count", "filtered_count", "scout_count", "candidate_count")},
            "items": [
                {key: item.get(key) for key in ("rank", "symbol", "context_score", "candidate_grade")}
                for item in state.get("items") or []
            ],
        }
    catalog = MarketBriefStore(SOURCES).catalog()
    # The investor-flow source contract the producer names when board flows exist — the string
    # whose documented unit (``kis_market_investor_flow.py``: share counts) ``flows.boards[].unit`` uses.
    investor_flow_contract = build_market_context(
        None, "2026-09-22", "2026-09-23T01:39:00+00:00",
        kospi_flow_days=[InvestorFlowDay(date="20260922", foreign_net=-7214.0, inst_net=1200.0)],
    ).to_dict()["data_sources"]["investor_flow"]
    return {
        "investor_flow_contract": investor_flow_contract,
        "scan_freshness": [
            {"asof": asof, "now": now.isoformat(), "age_minutes": _age_minutes(asof, now),
             "freshness": scan_freshness(_age_minutes(asof, now))}
            for asof, now in FRESHNESS_CASES
        ],
        "section_freshness": {
            tag: {
                "sector_rs": scan_freshness(_age_minutes(snapshot["sector_rs"].get("asof"), now)),
                "sector_flow": scan_freshness(_age_minutes(snapshot["sector_flow"].get("asof"), now)),
                "candidates": scan_freshness(_age_minutes(snapshot["candidates"].get("created_at_utc"), now)),
                "candidates_expired": is_expired(snapshot["candidates"]["expires_at"], now),
            }
            for tag, now in NOW.items()
        },
        "kr_lanes": [{"lane": lane["lane"], "count": lane["count"], "status": lane["status"],
                      "missing_capability": lane["missing_capability"]}
                     for lane in pipeline["lanes"]],
        "kr_holding_count": positions["count"],
        "partitions": partitions,
        "us_book": {
            "book_status": book["book_status"],
            "pending": len(book["pending"]),
            "band_states": band_states,
            "open_positions": len(open_rows),
        },
        "us_observe": observe,
        "briefs": {
            "briefs": [
                {"briefing_id": item.briefing_id, "kind": item.kind.value, "session_date": item.session_date,
                 "sequence": item.sequence, "data_cutoff": item.data_cutoff}
                for item in catalog.briefs
            ],
            "errors": [{"file": name, "error": error} for name, error in catalog.errors],
        },
        "trading_date": {
            tag: {market: market_trading_date(market, now) for market in ("KR", "US")}
            for tag, now in NOW.items()
        } | {"US_DST_EDGE": {"US": market_trading_date("US", datetime(2026, 11, 1, 4, 30, tzinfo=UTC)),
                             "US_BEFORE": market_trading_date("US", datetime(2026, 11, 1, 3, 30, tzinfo=UTC)
                                                              - timedelta(minutes=1))}},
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
        "stage1": _stage1(),
    }
    target = HERE / "python_expected.json"
    target.write_text(
        json.dumps(expected, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {target}")


if __name__ == "__main__":
    main()
