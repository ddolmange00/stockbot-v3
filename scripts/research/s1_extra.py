"""S1 보조 표 — 사전등록 §9(a·b·c)·§5 가 요구하는 것만. 판정 규칙은 s1_selection 의 함수 그대로."""
import json
import sys
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

REPO = Path(r"C:\Users\ddolm\orca\stockbot-v3")
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))
from scripts.research import s1_selection as s1  # noqa: E402

OUT = REPO / "data/research/s1-selection/report"
cols = ["kind", "pair", "instrument", "decided", "cohort", "touched", "K20", "x_reached", "x_held", "E", "X", "F17",
        *[f"F{i:02d}" for i in range(1, 24) if i != 17]]
ev = pq.read_table(REPO / "data/research/s1-selection/events_KR.parquet", columns=cols,
                   filters=[("cohort", "=", "Z")]).to_pandas(types_mapper={pa.bool_(): pd.BooleanDtype()}.get)
ev["K20"] = ev["K20"].astype(object)
z = ev[ev["touched"].fillna(False).astype(bool) & ev["K20"].isin([s1.COLLAPSED, s1.HELD])].copy()
z["y"] = (z["K20"] == s1.COLLAPSED).astype(float)
dev, val = z[z["decided"] <= s1.DEV_END], z[z["decided"] >= s1.VAL_FROM]
out = {}

# a: D3 단독 — 경계는 코호트 Z DEV 전체(사전등록 그대로), 비교는 D3 행만
d3 = {}
for f in s1.FEATURES:
    edges = None
    if f not in s1.BOOLEAN and f != "F17":
        edges = np.quantile(dev[f].dropna(), [0.2, 0.4, 0.6, 0.8])
    dd = dev[dev["pair"] == "D3_DOWNTREND_SUPPORT_LADDER:T4"]
    vv = val[val["pair"] == "D3_DOWNTREND_SUPPORT_LADDER:T4"]
    dd = dd.assign(g=s1._groups(dd[f], f, edges)).dropna(subset=["g"])
    vv = vv.assign(g=s1._groups(vv[f], f, edges)).dropna(subset=["g"])
    r = dd.groupby("g")["y"].agg(["mean", "size"])
    r = r[r["size"] >= s1.MIN_CELL]
    if len(r) < 2:
        continue
    w, b = r["mean"].idxmax(), r["mean"].idxmin()
    dc, vc = s1.pair_contrast(dd, w, b), s1.pair_contrast(vv, w, b)
    yrs = []
    for _, yp in dd.assign(year=dd["decided"] // 10000).groupby("year"):
        c = s1.pair_contrast(yp, w, b)
        if c is not None:
            yrs.append(np.sign(c["diff"]) == np.sign(dc["diff"]))
    ys = float(np.mean(yrs)) if yrs else float("nan")
    sep = dc and abs(dc["t"]) >= 3.0 and vc is not None and np.sign(vc["diff"]) == np.sign(dc["diff"]) and ys >= 0.6
    d3[f] = {"worst": str(w), "best": str(b), "rates": {str(k): round(v, 3) for k, v in r["mean"].items()},
             "sizes": {str(k): int(v) for k, v in r["size"].items()}, "dev": dc, "val": vc, "years_same_sign": ys,
             "verdict": "SEPARATES" if sep else "NO"}
out["a_D3_within"] = d3
out["a_D3_rate"] = {"dev": float(dev[dev["pair"].str.startswith("D3")]["y"].mean()),
                    "n_dev": int((dev["pair"].str.startswith("D3")).sum())}

# 로지스틱 계수(코호트 Z) — 변동성 등 동시 투입에서 재무가 남는가(보고)
lg = s1.logit_auc(dev, val)
out["logit"] = {"auc_dev": lg["auc_dev"], "auc_val": lg["auc_val"],
                "coef": {k: round(v, 3) for k, v in lg["coef"].items() if not k.endswith("_na")}}

# 변동성 칸 안에서 재무(F18·F19·F21)가 가르는가(보고 — K20 의 고정 % 장벽은 변동성이 크면 붕괴 쪽에 기계적으로 불리)
vol_edges = np.quantile(dev["F14"].dropna(), [0.2, 0.4, 0.6, 0.8])
strat = {}
for f in ("F18", "F19"):
    rows = []
    for name, df in (("dev", dev), ("val", val)):
        g = df.assign(v=np.searchsorted(vol_edges, df["F14"].to_numpy(), side="right") + 1).dropna(subset=[f])
        for q, p in g.groupby("v"):
            a_, b_ = p[p[f] == 0]["y"], p[p[f] == 1]["y"]
            rows.append({"set": name, "vol_q": int(q), "n0": len(a_), "n1": len(b_),
                         "collapse_if_0": round(float(a_.mean()), 3) if len(a_) else None,
                         "collapse_if_1": round(float(b_.mean()), 3) if len(b_) else None})
    strat[f] = rows
out["fund_within_vol"] = strat

# b: 먼 지지선 표
out["b_far_support"] = s1.far_support(z)

# S1-A 국면 표(B10 우위, D3·B2·C3 와 아키타입 합산)
reg = json.load(open(OUT / "s1a_regime.json", encoding="utf-8"))
out["regime_selected"] = [r for r in reg if r["pair"].split(":")[0] in ("D3_DOWNTREND_SUPPORT_LADDER", "B2_FLIP_RETEST",
                                                                         "C3_SMA50_FIRST_TOUCH", "D1_BOX_BOTTOM")]

# c: 자본 순서 표와 S1-A 우위 순위
cap = json.load(open(REPO / "strategies/capital/setup_priority.v1.json", encoding="utf-8"))
out["capital_table_keys"] = list(cap.keys())[:10]
(OUT / "s1_extra.json").write_text(json.dumps(out, indent=1, default=s1._json, ensure_ascii=False), encoding="utf-8")

# 삼천당제약 000250 — 코호트 Z 사건(서술)
sc = ev[(ev["instrument"] == "000250") & ev["touched"].fillna(False).astype(bool)]
show = sc[["pair", "decided", "K20", "E", "X", "F01", "F02", "F04", "F05", "F08", "F14", "F18", "F19", "F21", "F23"]]
show.sort_values("decided").to_csv(OUT / "s1_case_000250.csv", index=False, encoding="utf-8-sig")
print(json.dumps({k: v for k, v in out.items() if k not in ("fund_within_vol", "a_D3_within", "regime_selected")},
                 indent=1, default=s1._json, ensure_ascii=False)[:3000])
print("D3 within:")
for f, r in d3.items():
    print(f" {f} {r['verdict']} worst={r['worst']} best={r['best']} diff={r['dev']['diff']:+.3f} t={r['dev']['t']:+.2f} "
          f"val={(r['val'] or {}).get('diff', float('nan')):+.3f} yrs={r['years_same_sign']:.2f} rates={r['rates']}")
print("fund within vol:")
for f, rows in strat.items():
    for r in rows:
        print(f" {f} {r}")
print("regime:")
for r in out["regime_selected"]:
    print(" ", r)
print("000250 events:", len(sc))
print(show.sort_values("decided").groupby("pair")["K20"].value_counts().to_string())
