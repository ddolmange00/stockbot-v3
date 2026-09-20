"""Research Gate v0 shadow router. Research-only; never removes trading candidates."""
from __future__ import annotations
import json
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CAND = ROOT / "output/candidates/US_INTRADAY_2026-09-16.json"
OUT = ROOT / "output/research_gate_shadow_2026-09-16.json"

# v0 intentionally uses only facts already present but NOT weighted by the trading rank.
# External-data triggers stay UNKNOWN until a complete structured enrichment exists.
def route(row: dict, event_symbols: set[str]) -> dict:
    symbol = row["symbol"]
    triggers = []
    unknown = ["earnings_revision", "analyst_revision", "financial_trend", "news_catalyst"]
    if symbol in event_symbols:
        triggers.append("INFORMATION_EVENT_SEC_8K")
    # Existing candidate quality is context only: it must not itself trigger research.
    lane = "LIGHT_RESEARCH" if triggers else "NO_RESEARCH"
    return {
        "symbol": symbol,
        "trading_rank": row["rank"],
        "research_lane": lane,
        "research_triggers": triggers,
        "external_triggers_unknown": unknown,
        "execution_authorized": False,
        "trading_candidate_preserved": True,
    }

def main() -> None:
    doc = json.loads(CAND.read_text(encoding="utf-8"))
    rows = doc["candidates"]
    sec = doc.get("provenance", {}).get("sec_8k_event", {})
    event_symbols = {x["symbol"] for x in sec.get("rows", []) if x.get("symbol")}
    routed = [route(x, event_symbols) for x in rows]
    counts = Counter(x["research_lane"] for x in routed)
    assert len(rows) == 839
    assert len(routed) == 839
    assert all(x["trading_candidate_preserved"] for x in routed)
    result = {
        "schema_version": "research_gate_shadow.v0",
        "mode": "SHADOW_RESEARCH_ONLY",
        "input_candidates": len(rows),
        "trading_candidates_preserved": len(routed),
        "sec_8k_event_symbols": len(event_symbols),
        "lane_counts": dict(counts),
        "external_enrichment_complete": False,
        "note": "No top-N target. Missing external axes remain UNKNOWN, never false/zero.",
        "rows": routed,
    }
    OUT.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k:v for k,v in result.items() if k != "rows"}, ensure_ascii=False))

if __name__ == "__main__":
    main()

