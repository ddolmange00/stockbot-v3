"""S1 사전등록 §2 민감도(fired = True 만, T 종가 기준) + §4 S1-C(아키타입별 UP vs DOWN 특징, 보고만).

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\s1_extra_sensitivity.py
"""
import json
import sys
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))
from scripts.research import s1_selection as s1  # noqa: E402

OUT = REPO / "data/research/s1-selection/report"
cols = ["kind", "pair", "decided", "fired", "B10", "B10_tclose", *[f"F{i:02d}" for i in range(1, 24) if i not in (15, 23)],
        "F17"]
ev = pq.read_table(REPO / "data/research/s1-selection/events_KR.parquet", columns=list(dict.fromkeys(cols)),
                   filters=[("kind", "in", ["PAIR", "R0V"])]).to_pandas(
    strings_to_categorical=True, types_mapper={pa.bool_(): pd.BooleanDtype()}.get)
for c in ("B10", "B10_tclose"):
    ev[c] = ev[c].astype(object)
ev["pair"] = ev["pair"].astype(str)
ev["kind"] = ev["kind"].astype(str)
dev = ev[ev["decided"] <= s1.DEV_END]
val = ev[ev["decided"] >= s1.VAL_FROM]

out: dict = {"fired": [], "tclose": []}
for pair in sorted(ev.loc[ev["kind"] == "PAIR", "pair"].unique()):
    row = {"pair": pair}
    for name, sub in (("dev", dev), ("val", val)):
        p = sub[(sub["kind"] == "PAIR") & (sub["pair"] == pair)]
        cv = sub[(sub["kind"] == "R0V") & (sub["pair"] == pair)]
        pf = p[p["fired"].fillna(False).astype(bool)]
        row[f"{name}_n_fired"] = len(pf)
        row[f"{name}_fired_rates"] = s1.rates(pf, "B10", True) if len(pf) else {}
        row[f"{name}_fired_edge"] = s1.paired_edge(pf, cv, "B10", True) if len(pf) > 1 else {}
        row[f"{name}_tclose_edge"] = s1.paired_edge(p, cv, "B10_tclose", True)
    out["fired"].append(row)

# S1-C: 아키타입별(A~F) PAIR 행, B10 UP vs DOWN(NONE·ENDED·CUT 제외 — 보고만), y = DOWN, 쌍 안 비교
s1c = {}
feats = [f for f in s1.FEATURES if f not in ("F15", "F23")]
for arch in "ABCDEF":
    p = ev[(ev["kind"] == "PAIR") & ev["pair"].str.startswith(arch) & ev["B10"].isin([s1.UP, s1.DOWN])].copy()
    p["y"] = (p["B10"] == s1.DOWN).astype(float)
    d, v = p[p["decided"] <= s1.DEV_END], p[p["decided"] >= s1.VAL_FROM]
    res = {"n_dev": len(d), "down_rate_dev": float(d["y"].mean()) if len(d) else None, "features": {}}
    for f in feats:
        res["features"][f] = s1.within_pair(d, v, f)
    s1c[arch] = res
out["s1c"] = s1c
(OUT / "s1_sensitivity.json").write_text(json.dumps(out, indent=1, default=s1._json, ensure_ascii=False), encoding="utf-8")

f2 = lambda x: "" if x is None else f"{x:+.3f}"  # noqa: E731
print("pair | n_fired | fired edge t | val | tclose edge t")
for r in out["fired"]:
    e, v, tc = r["dev_fired_edge"], r["val_fired_edge"], r["dev_tclose_edge"]
    print(r["pair"], r["dev_n_fired"], f2(e.get("edge")), f2(e.get("t")), f2(v.get("edge")), "|", f2(tc.get("edge")), f2(tc.get("t")))
print("S1-C:")
for a, r in s1c.items():
    seps = {f: (round(x["dev"]["diff"], 3), round(x["dev"]["t"], 1), x["worst"], x["best"]) for f, x in r["features"].items()
            if x.get("verdict") == "SEPARATES"}
    print(a, r["n_dev"], round(r["down_rate_dev"] or 0, 3), seps)
