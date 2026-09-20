import json, sys
from pathlib import Path
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parent
RUN = ROOT / "output" / "runs" / "2026-09-17"
BATCH = RUN / "rich_batches"
RUN.mkdir(parents=True, exist_ok=True)
BATCH.mkdir(parents=True, exist_ok=True)

def atomic_json(path, obj):
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(obj, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(path)

def checkpoint():
    files = sorted(BATCH.glob("rich_*.json"))
    rows = sum(len(json.loads(p.read_text(encoding="utf-8"))) for p in files)
    cp = {"status":"IN_PROGRESS","completed_batches":[p.stem for p in files],"persisted_rows":rows,"updated_at":datetime.now(timezone.utc).isoformat()}
    atomic_json(RUN / "checkpoint.json", cp)
    return cp

if __name__ == "__main__":
    print(json.dumps(checkpoint(), ensure_ascii=False))