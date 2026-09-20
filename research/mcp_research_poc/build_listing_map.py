import json
from pathlib import Path
from collections import Counter

ROOT = Path(__file__).resolve().parents[2]
UNIVERSE = ROOT / "data/us/observe/universe"
CANDIDATES = ROOT / "research/mcp_research_poc/output/candidates/US_INTRADAY_2026-09-16.json"
OUTPUT = ROOT / "research/mcp_research_poc/output/listing_map_input.json"

data = json.loads(CANDIDATES.read_text(encoding="utf-8"))
candidates = data["candidates"]
symbols = {x["symbol"] for x in candidates}
exchange_by_symbol = {}

for line in (UNIVERSE / "nasdaqlisted.txt").read_text(encoding="utf-8", errors="ignore").splitlines()[1:]:
    parts = line.split("|")
    if parts and parts[0] in symbols:
        exchange_by_symbol[parts[0]] = "XNAS"
other_map = {"N": "XNYS", "A": "XASE", "P": "ARCX", "Z": "XCBO"}
for line in (UNIVERSE / "otherlisted.txt").read_text(encoding="utf-8", errors="ignore").splitlines()[1:]:
    parts = line.split("|")
    if len(parts) > 6 and parts[0] in symbols:
        exchange_by_symbol[parts[0]] = other_map.get(parts[6], parts[6])

rows = []
for x in candidates:
    symbol = x["symbol"]
    mic = exchange_by_symbol.get(symbol)
    rows.append({
        "symbol": symbol,
        "listing": f"{mic}:{symbol}" if mic else None,
        "sector": x.get("sector"),
        "context_score": x.get("context_score"),
        "playbook_score": x.get("playbook_score"),
    })

assert len(candidates) == 839, f"unexpected candidate count: {len(candidates)}"
assert len(rows) == 839
OUTPUT.write_text(json.dumps(rows, indent=2), encoding="utf-8")
print("CANDIDATES", len(rows))
print("MAPPED", sum(bool(x["listing"]) for x in rows))
print("MISSING", sum(not x["listing"] for x in rows))
print("EXCHANGES", dict(Counter((x["listing"] or "MISS").split(":")[0] for x in rows)))
print("MISSING_SYMBOLS", [x["symbol"] for x in rows if not x["listing"]])